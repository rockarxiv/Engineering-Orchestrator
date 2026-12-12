//! The developer pack's role wiring (`wiring.ts`, rust/W8.md P5): where a finished run sends its
//! item (`resolveNextState`) and what the pack leaves in the thread for it (`onRunSucceeded`).
//!
//! `resolveNextState` decides and nothing more: it answers the step to move to, or to park, and
//! the core's `transitionItem` writes it (invariant 1). Both are answered here for every action
//! the pack claims — the assistant's chat with its trial loop and a module's scenario chat among
//! them (W8 LC-1) — with one exception handed to Node's pack whole: any call whose
//! `packMeaningInForce` the core cannot vouch for (`registry_answers::pack_meaning_in_force`
//! answering none), which Node's registry decides.

pub mod outputs;
pub mod unchanged;

use eo_core::core::repo::pipelines::list_pipeline_steps;
use eo_core::core::repo::versions::step_for_item;
use eo_core::core::roles::{intake, interpretation, posters as role_posters, review_verdict};
use eo_core::core::supervisor::registry_answers::pack_meaning_in_force;
use eo_core::core::supervisor::route_result::route_result;
use eo_core::core::unported::Deps;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::answering::{
    Native, as_sent, js_string, read, require_agent, require_item, text, thrown,
};
use crate::registry::{BUILTINS, ROLES};

/// `INTERPRET_ACTION`.
const INTERPRET_ACTION: &str = "interpret";
/// `INTAKE_ACTION`.
const INTAKE_ACTION: &str = "intake";
/// `RESPOND_ACTION`.
const RESPOND_ACTION: &str = "respond";
/// `ASSIST_ACTION`.
const ASSIST_ACTION: &str = "assist";
/// `SCENARIO_ACTION`.
const SCENARIO_ACTION: &str = "scenario";
/// `PLAN_COMMENT_RESPONSE_ACTION`.
const PLAN_COMMENT_RESPONSE_ACTION: &str = "plan_comment_response";
/// `REVIEW_PLAN_ACTION`.
const REVIEW_PLAN_ACTION: &str = "review_plan";

/// `ownFunctions`: the functions this pack's `builtin` steps run.
fn own_function(action: &str) -> bool {
    BUILTINS.iter().any(|builtin| builtin.action == action)
}

/// `claimedActions(contributed)`: this pack's builtins and every action one of its roles
/// declares a schema for.
pub fn claimed(action: &str) -> bool {
    own_function(action) || ROLES.iter().any(|role| role.schemas.contains(&action))
}

/// `actionOverrideFor(developerRegistry(), action, getItemType(db, item.typeId) ??
/// UNKNOWN_ITEM_TYPE)`: the type's own override of the action, else the default the pack's role
/// declares for the type's kind; `{ schema, resultKey, poster }`.
pub fn action_override_for(
    connection: &Connection,
    item: &Value,
    action: &str,
) -> Result<Option<Value>, String> {
    let type_ = match text(item, "typeId") {
        Some(id) => eo_core::core::record::replica::get_item_type(connection, id)
            .map_err(|error| error.to_string())?,
        None => None,
    };
    if let Some(own) = type_
        .as_ref()
        .and_then(|type_| type_["actionOverrides"].as_object())
        .and_then(|overrides| overrides.get(action))
    {
        return Ok(Some(own.clone()));
    }
    let container = type_
        .as_ref()
        .is_some_and(|type_| type_["container"] == Value::Bool(true));
    let defaults = ROLES.iter().find_map(|role| {
        role.action_defaults
            .iter()
            .find(|defaults| defaults.action == action)
    });
    Ok(defaults.map(|defaults| {
        let chosen = if container {
            &defaults.container
        } else {
            &defaults.leaf
        };
        json!({ "schema": chosen.schema, "resultKey": chosen.result_key, "poster": chosen.poster })
    }))
}

/// A verdict as the step declares it: `approve` is `approved`, `reject` `changes_requested`, and
/// a reviewer that cannot decide says so.
fn verdict_key(verdict: &str) -> &'static str {
    match verdict {
        "needs_user_input" => "needs_user_input",
        "approve" => "approved",
        _ => "changes_requested",
    }
}

/// `resultKeyFor(db, contributed, action, parsedResult, item, ownFunctions, routed)`, as
/// `resolveNextState` asks it: `routed` is the step routed from, for an `implement`, whose run is
/// the newest implementation on that step.
fn result_key_for(
    deps: Deps<'_>,
    action: &str,
    parsed: &Value,
    item: &Value,
    routed: Option<&str>,
) -> Result<Value, String> {
    read(deps.store, |connection| {
        let run = match routed {
            Some(step_id) => unchanged::routed_implement_run(
                connection,
                text(item, "id").unwrap_or_default(),
                step_id,
            )?,
            None => None,
        };
        result_key_on(
            connection,
            action,
            parsed,
            item,
            routed.map(|step_id| (run.as_ref(), step_id)),
        )
    })
}

/// `resultKeyFor(db, contributed, action, parsedResult, item, ownFunctions, routed)` on an open
/// connection: which of the step's declared results this run produced, or `null` (no route, a
/// person is asked). `routed` is the run whose result this is and the step it is routed from,
/// where the caller knows them; absent, an implementation reports `done`.
fn result_key_on(
    connection: &Connection,
    action: &str,
    parsed: &Value,
    item: &Value,
    routed: Option<(Option<&Value>, &str)>,
) -> Result<Value, String> {
    if action == INTERPRET_ACTION {
        return Ok(Value::Null);
    }
    if own_function(action) {
        return Ok(match parsed.get("result") {
            Some(Value::String(reported)) => Value::String(reported.clone()),
            _ => Value::Null,
        });
    }
    if action == "review" {
        return Ok(outputs::review(parsed).map_or(Value::Null, |review| {
            json!(verdict_key(review["verdict"].as_str().unwrap_or_default()))
        }));
    }
    if action == PLAN_COMMENT_RESPONSE_ACTION {
        return Ok(json!("planned"));
    }
    if action == REVIEW_PLAN_ACTION {
        return Ok(outputs::review_plan(parsed).map_or(Value::Null, |review| {
            json!(verdict_key(review["verdict"].as_str().unwrap_or_default()))
        }));
    }
    if action == ASSIST_ACTION || action == SCENARIO_ACTION {
        return Ok(Value::Null);
    }
    if let Some(override_) = action_override_for(connection, item, action)? {
        return Ok(override_.get("resultKey").cloned().unwrap_or(Value::Null));
    }
    if action == INTAKE_ACTION {
        // `answeredContainer`: by the type's flag, read from the answer rather than the item.
        if let Some(slug) = outputs::intake_type(parsed) {
            let project = item.get("projectId").cloned().unwrap_or(Value::Null);
            let container = matches!(
                intake::resolve_item_type_on(connection, &project, slug, None)
                    .map_err(|error| error.to_string())?,
                Ok(found) if found.container
            );
            if !container {
                return Ok(json!("classified_non_feature"));
            }
        }
        return Ok(json!("done"));
    }
    if action == "implement"
        && let Some((run, step_id)) = routed
    {
        return Ok(json!(
            unchanged::implement_outcome(connection, item, run, step_id)?.result
        ));
    }
    Ok(json!("done"))
}

/// `createRunResultKey(db)(run, item)` (EO-710): which declared result a finished run produced, as
/// this pack reads its answer, for a module reading an item's runs and the run that moved it
/// (rust/W8.md LE-2). `None` is "no opinion": an action the pack does not claim, one whose role
/// leaves the pack's meaning out of force, and one whose meaning the core cannot vouch for
/// (`pack_meaning_in_force` answering none: a definition the judge cannot read), where the module is handed the key the run reported.
pub fn run_result_key(
    connection: &Connection,
    run: &Value,
    item: &Value,
) -> Result<Option<Value>, String> {
    let action = text(run, "action").unwrap_or_default();
    if !claimed(action) {
        return Ok(None);
    }
    let role = match text(run, "agentId") {
        None => None,
        Some(agent) => eo_core::core::repo::agents::get_agent(connection, agent)
            .map_err(|error| error.to_string())?
            .and_then(|agent| text(&agent, "role").map(str::to_owned)),
    };
    let meaning = pack_meaning_in_force(
        connection,
        text(item, "id").unwrap_or_default(),
        role.as_deref(),
        action,
    )?;
    if meaning != Some(true) {
        return Ok(None);
    }
    // `parsedResultOf(run.result)`.
    let result = run.get("result").unwrap_or(&Value::Null);
    let parsed = match result {
        Value::Object(fields) if fields.contains_key("parsed") => &fields["parsed"],
        other => other,
    };
    let routed = text(run, "stepId").map(|step_id| (Some(run), step_id));
    result_key_on(connection, action, parsed, item, routed).map(Some)
}

/// The role a call names: a string, else none (`(role as string | null) ?? null`).
fn role_of(args: &Value) -> Option<&str> {
    args.get("role").and_then(Value::as_str)
}

/// `registry.resolveNextState({ currentStepId, parsedResult, action, itemId, role })`
/// (`coreLoop.ts`' `registryAnswers`): `{ claimed: false }` where the pack has no opinion, else
/// `{ claimed: true, next }` with the `NextStep` the route gives. None where the core cannot vouch
/// for `packMeaningInForce`, which Node's pack answers.
pub fn resolve_next_state(deps: Deps<'_>, args: &Value) -> Native {
    let answer = (|| -> Result<Option<Value>, String> {
        let action = js_string(args.get("action").unwrap_or(&Value::Null));
        let role = role_of(args);
        let found = read(deps.store, |connection| {
            let item = require_item(connection, args.get("itemId").unwrap_or(&Value::Null))?;
            let meaning = pack_meaning_in_force(
                connection,
                text(&item, "id").unwrap_or_default(),
                role,
                &action,
            )?;
            let Some(meaning) = meaning else {
                return Ok(None);
            };
            if !meaning {
                return Ok(Some(None));
            }
            let steps = list_pipeline_steps(connection).map_err(|error| error.to_string())?;
            let current =
                match step_for_item(connection, &item).map_err(|error| error.to_string())? {
                    Some(step) => Some(step),
                    None => steps
                        .iter()
                        .find(|step| Some(&step["id"]) == args.get("currentStepId"))
                        .cloned(),
                };
            Ok(Some(current.map(|current| (item, steps, current))))
        })?;
        let Some(found) = found else {
            return Ok(None);
        };
        let Some((item, steps, current)) = found else {
            return Ok(Some(json!({ "claimed": false })));
        };
        if !claimed(&action) {
            return Ok(Some(json!({ "claimed": false })));
        }
        let parsed = args.get("parsedResult").cloned().unwrap_or(Value::Null);
        let routed = (action == "implement").then(|| text(&current, "id").unwrap_or_default());
        let key = result_key_for(deps, &action, &parsed, &item, routed)?;
        let next = route_result(deps, &current, &steps, &key, &item).map_err(thrown)?;
        Ok(Some(json!({ "claimed": true, "next": as_sent(next) })))
    })();
    answer.transpose()
}

/// `pack.onRunSucceeded({ itemId, agentId, action, parsedResult, runId })`: what the pack leaves
/// in the thread for an action it means something by, then `null`. None where the core cannot
/// vouch for `packMeaningInForce`.
pub fn on_run_succeeded(deps: Deps<'_>, args: &Value) -> Native {
    let answer = (|| -> Result<Option<Value>, String> {
        let action = js_string(args.get("action").unwrap_or(&Value::Null));
        let run_id = js_string(args.get("runId").unwrap_or(&Value::Null));
        let parsed = args.get("parsedResult").cloned().unwrap_or(Value::Null);
        let read_out = read(deps.store, |connection| {
            let item = require_item(connection, args.get("itemId").unwrap_or(&Value::Null))?;
            let agent = require_agent(connection, args.get("agentId").unwrap_or(&Value::Null))?;
            let meaning = pack_meaning_in_force(
                connection,
                text(&item, "id").unwrap_or_default(),
                text(&agent, "role"),
                &action,
            )?;
            let override_ = match meaning {
                Some(true) => action_override_for(connection, &item, &action)?,
                _ => None,
            };
            Ok((item, agent, meaning, override_))
        })?;
        let (item, agent, meaning, override_) = read_out;
        match meaning {
            None => return Ok(None),
            Some(false) => return Ok(Some(Value::Null)),
            Some(true) => {}
        }
        let store = deps.store;
        let agent_id = text(&agent, "id").unwrap_or_default();
        if let Some(override_) = override_ {
            if let Some(poster) = override_.get("poster").and_then(Value::as_str) {
                crate::posters::post_named(store, poster, &item, agent_id, &run_id, &parsed)?;
            }
            return Ok(Some(Value::Null));
        }
        match action.as_str() {
            "implement" => {
                role_posters::post_implement_handoff(store, &item, agent_id, &run_id, &parsed)
                    .map_err(thrown)?;
                unchanged::post_review_skipped_note(store, &item, &run_id)?;
            }
            PLAN_COMMENT_RESPONSE_ACTION => {
                crate::posters::post_comment_plan(store, &item, agent_id, &run_id, &parsed)?;
            }
            REVIEW_PLAN_ACTION => {
                crate::posters::post_plan_review(store, &item, agent_id, &run_id, &parsed)?;
            }
            INTAKE_ACTION => {
                intake::post_intake_summary(store, &item, agent_id, &run_id, &parsed)
                    .map_err(thrown)?;
            }
            // `postAssistReply`, `emitPush` and `continueTrialLoop` (rust/W8.md C8a, C8b, LC-1):
            // the reply posted, the catalogue told of modules it saved, and a draft returned while
            // a design is under test classified and left a design card or applied to the trial.
            ASSIST_ACTION => {
                let posted = eo_core::core::roles::assist_reply::post_assist_reply(
                    deps, &item, agent_id, &run_id, &parsed,
                )
                .map_err(thrown)?;
                if posted.get("modulesSaved") == Some(&Value::Bool(true)) {
                    store.push("config:changed", json!({}));
                }
                let cards = posted
                    .get("draftCardIds")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                eo_core::core::trials::design::continue_trial_loop(deps, &item, &cards)
                    .map_err(thrown)?;
            }
            // `postScenarioReply` (rust/W8.md LC-1): what the system agent said in a module's
            // scenario chat, with EO's own record of the case it reports on.
            SCENARIO_ACTION => {
                eo_core::core::roles::scenario::post_scenario_reply(
                    deps, &item, agent_id, &run_id, &parsed,
                )
                .map_err(thrown)?;
            }
            INTERPRET_ACTION => {
                interpretation::post_interpretation(store, &item, agent_id, &run_id, &parsed)
                    .map_err(thrown)?;
            }
            RESPOND_ACTION => {
                role_posters::post_mention_reply(store, &item, agent_id, &run_id, &parsed)
                    .map_err(thrown)?;
            }
            "review" => {
                if let Some(review) = outputs::review(&parsed) {
                    review_verdict::post_review_feedback(store, &item, agent_id, &run_id, &review)
                        .map_err(thrown)?;
                }
            }
            _ => {}
        }
        Ok(Some(Value::Null))
    })();
    answer.transpose()
}
