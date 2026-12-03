//! W7d S1, the supervisor's helpers part 1 (rust/eo-core/src/core/supervisor) against what the TypeScript's
//! `supervisor/` functions do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.supervisorParts.test.ts`.
//!
//! As `tests/ported/trials.rs`: each call is made through the Rust on the case's rows with the
//! clock stopped, the questions it asks of functions not yet ported — and the installed pack's
//! `capacityKeyOf` and `dispatchGate` — answered from the recording's table, and must return or
//! throw what the TypeScript did and ask the same questions in the same order. What it announces
//! must be what the TypeScript's announced, whole, and the comment rows the case leaves must be
//! the TypeScript's, byte for byte.

use std::collections::{BTreeSet, HashSet};

use eo_shell::core::store::{Fired, Outcome};
use eo_shell::core::supervisor::asked::JsSet;
use eo_shell::core::supervisor::build_tick_input::{
    self as tick_input, Eligibility, PackScheduling, Tick,
};
use eo_shell::core::supervisor::{
    agent_comments, attempt_limit, build_dispatch_context, dependency_gates, dispatch_blockers,
    escalation, manual_dispatch, review_criteria, route_limits, route_result, step_attribution,
    stopped_by_hand, thread_reuse, workspace_resolution,
};
use eo_shell::core::unported::{Deps, Table};
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, questions, store_for, strings};

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn undefined() -> Value {
    eo_js::undefined_value()
}

fn or_undefined(value: Option<Value>) -> Value {
    value.unwrap_or_else(undefined)
}

fn nothing(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| undefined())
}

/// An item by id, or the subject as the recording gave it.
fn subject(deps: Deps<'_>, value: &Value) -> Outcome<Value> {
    match value {
        Value::String(id) => Ok(or_undefined(deps.get_item(id)?)),
        other => Ok(other.clone()),
    }
}

fn items_of(deps: Deps<'_>, ids: &Value) -> Outcome<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids.as_array().map(Vec::as_slice).unwrap_or_default() {
        if let Some(item) = deps.get_item(id.as_str().unwrap_or_default())? {
            out.push(item);
        }
    }
    Ok(out)
}

fn roles(options: &Value, key: &str) -> JsSet {
    options.get(key).map(JsSet::of).unwrap_or_default()
}

/// What the recording's options say `buildEligibilityInput` is given.
fn eligibility(options: &Value, now: i64) -> Eligibility {
    #[expect(clippy::cast_precision_loss, reason = "a time in milliseconds")]
    let mut given = Eligibility::new(
        options.get("paused") == Some(&Value::Bool(true)),
        options
            .get("now")
            .and_then(Value::as_f64)
            .unwrap_or(now as f64),
    );
    if let Some(limit) = options.get("attemptLimit").and_then(Value::as_f64) {
        given.attempt_limit = limit;
    }
    if let Some(hold) = options.get("watchHold") {
        given.watch_hold = hold.clone();
    }
    given.pause_exempt_roles = roles(options, "pauseExemptRoles");
    given
}

fn tick(options: &Value, now: i64) -> Tick {
    Tick {
        eligibility: eligibility(options, now),
        limits: options.get("limits").cloned().unwrap_or_else(|| {
            json!({ "globalConcurrency": 1, "perAgentConcurrency": 1, "perRepositoryConcurrency": 1 })
        }),
        trials_first: options.get("trialsFirst") == Some(&Value::Bool(true)),
        uncapped_roles: roles(options, "uncappedRoles"),
    }
}

/// One recorded call, made through the Rust.
#[expect(clippy::too_many_lines, reason = "one arm per recorded function")]
fn call(deps: Deps<'_>, function: &str, args: &[Value], now: i64) -> Outcome<Value> {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    // The pack's two callbacks, answered from the recording's table.
    let capacity = |item: &Value| deps.ask("capacityKeyOf", vec![item.clone()]);
    let gate =
        |item: &Value, step: &Value| deps.ask("dispatchGate", vec![item.clone(), step.clone()]);
    let scheduling = |options: &Value| PackScheduling {
        capacity_key_of: (options.get("capacity") == Some(&Value::Bool(true)))
            .then_some(&capacity as &dyn Fn(&Value) -> Outcome<Value>),
        dispatch_gate: (options.get("gate") == Some(&Value::Bool(true)))
            .then_some(&gate as &dyn Fn(&Value, &Value) -> Outcome<Value>),
    };
    let capacity_if = |on: &Value| {
        (on == &Value::Bool(true)).then_some(&capacity as &dyn Fn(&Value) -> Outcome<Value>)
    };
    let string = |value: Outcome<String>| value.map(Value::String);
    match function {
        "buildEligibilityInput" => {
            tick_input::build_eligibility_input(deps, scheduling(a(0)), &eligibility(a(0), now))
        }
        "buildTickInput" => tick_input::build_tick_input(deps, scheduling(a(0)), &tick(a(0), now)),
        "tickOf" => tick_input::tick_of(deps, scheduling(a(0)), &tick(a(0), now)),
        "dispatchBlockerOf" => {
            tick_input::dispatch_blocker_of(deps, scheduling(a(0)), &eligibility(a(0), now), &t(1))
        }
        "dispatchedPlaces" => {
            let (dispatched_in, claimed_in) =
                tick_input::dispatched_places(deps, &items_of(deps, a(0))?, capacity_if(a(1)))?;
            Ok(json!({ "dispatchedIn": dispatched_in, "claimedIn": claimed_in }))
        }
        "freezeLegacyDispatches" => {
            tick_input::freeze_legacy_dispatches(deps, capacity_if(a(0))).map(|read| json!(read))
        }
        "touchesHoldsOf" => {
            tick_input::touches_holds_of(deps, &items_of(deps, a(0))?, capacity_if(a(1)))
                .map(|holds| holds.to_json())
        }
        "retryBackoffFor" => Ok(
            tick_input::retry_backoff_for(a(0).as_f64().unwrap_or(f64::NAN))
                .map_or_else(undefined, |wait| json!(wait as i64)),
        ),
        "archivedProjectBlocker" => tick_input::archived_project_blocker(deps, &t(0)),
        "namedBlocker" => tick_input::named_blocker(deps, a(0)),
        "routeOverruns" => {
            let held = route_limits::route_overruns(deps, &items_of(deps, a(0))?)?;
            Ok(
                json!({ "$map": held.into_iter().map(|(id, overrun)| json!([id, overrun])).collect::<Vec<_>>() }),
            )
        }
        "routeOverrunFor" => {
            let item = subject(deps, a(0))?;
            Ok(route_limits::route_overrun_for(deps, &item)?.unwrap_or(Value::Null))
        }
        "routeLimitComment" => {
            let lines: Vec<String> = a(2)
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Ok(json!(route_limits::route_limit_comment(a(0), a(1), &lines)))
        }
        "routeResult" => {
            let steps = a(1).as_array().cloned().unwrap_or_default();
            let item = subject(deps, a(3))?;
            route_result::route_result(deps, a(0), &steps, a(2), &item)
        }
        "handOffRefusal" => {
            let item = subject(deps, a(0))?;
            Ok(route_result::hand_off_refusal(deps, &item, a(1))?
                .map_or(Value::Null, Value::String))
        }
        "reportedResultKey" => Ok(json!(route_result::reported_result_key(a(0)))),
        "resolveAndValidateMentions" => escalation::resolve_and_validate_mentions(
            deps,
            a(0).as_array().map(Vec::as_slice).unwrap_or_default(),
        ),
        "computeMentionDepth" => {
            escalation::compute_mention_depth(deps, &t(0)).map(|depth| json!(depth))
        }
        "agentMentionChain" => escalation::agent_mention_chain(deps, &t(0), &t(1)),
        "writeAgentComment" => agent_comments::write_agent_comment(deps, a(0), a(1)),
        "stepsOf" | "latestCommentPerStep" => {
            let list = |index: usize| a(index).as_array().cloned().unwrap_or_default();
            if function == "stepsOf" {
                let attribution =
                    step_attribution::create_step_attribution(a(0), &list(1), &list(2))?;
                Ok(Value::Array(step_attribution::steps_of(
                    &attribution,
                    &list(3),
                )))
            } else {
                let attribution =
                    step_attribution::create_step_attribution(a(1), &list(2), &list(3))?;
                step_attribution::latest_comment_per_step(&list(0), &attribution).map(Value::Array)
            }
        }
        "humanCommentsSince" => step_attribution::human_comments_since(
            a(0).as_array().map(Vec::as_slice).unwrap_or_default(),
            Some(a(1)).filter(|prior| !prior.is_null()),
        )
        .map(Value::Array),
        "lastRunOf" => step_attribution::last_run_of(
            a(0).as_array().map(Vec::as_slice).unwrap_or_default(),
            a(1),
        )
        .map(or_undefined),
        "recordStop" => nothing(stopped_by_hand::record_stop(deps, &t(0), &t(1))),
        "stopStands" => {
            stopped_by_hand::stop_stands(deps, &t(0), &t(1)).map(|stands| json!(stands))
        }
        "clearStop" => nothing(stopped_by_hand::clear_stop(deps, &t(0))),
        "attemptLimitStop" => Ok(json!(attempt_limit::attempt_limit_stop(
            a(0).as_f64().unwrap_or(f64::NAN),
            &t(1),
            a(2).as_f64().unwrap_or(f64::NAN)
        ))),
        "isAttemptLimitStop" => Ok(json!(attempt_limit::is_attempt_limit_stop(&t(0)))),
        "missingCriteriaRefusal" => string(review_criteria::missing_criteria_refusal(a(0), a(1))),
        "parkedForMissingCriteria" => {
            review_criteria::parked_for_missing_criteria(deps, &t(0)).map(|parked| json!(parked))
        }
        "isMissingCriteriaAsk" => Ok(json!(review_criteria::is_missing_criteria_ask(&t(0)))),
        "declaresNoCriteria" => {
            review_criteria::declares_no_criteria(a(0), a(1)).map(|none| json!(none))
        }
        "noteDependencyRegression" => {
            nothing(dependency_gates::note_dependency_regression(deps, a(0)))
        }
        "conversationActionFor" => Ok(manual_dispatch::conversation_action_for(a(0).as_str())
            .map_or_else(undefined, |action| json!(action))),
        "rerunContract" => {
            Ok(manual_dispatch::rerun_contract(deps, &t(0), &t(1), a(2))?.unwrap_or(Value::Null))
        }
        "findPendingResponses" => manual_dispatch::find_pending_responses(
            deps,
            a(0).as_array().map(Vec::as_slice).unwrap_or_default(),
        )
        .map(Value::Array),
        "newestParkedRun" => manual_dispatch::newest_parked_run(deps, &t(0)).map(or_undefined),
        "findPendingInterpretations" => manual_dispatch::find_pending_interpretations(
            deps,
            a(0).as_array().map(Vec::as_slice).unwrap_or_default(),
            a(1) == &Value::Bool(true),
        )
        .map(Value::Array),
        "workspaceFor" => {
            let item = subject(deps, a(0))?;
            workspace_resolution::workspace_for(deps, &item).map(or_undefined)
        }
        "stepPickedWorkspace" => {
            let item = subject(deps, a(0))?;
            workspace_resolution::step_picked_workspace(deps, &item).map(or_undefined)
        }
        "skillRunScope" => {
            let item = subject(deps, a(0))?;
            workspace_resolution::skill_run_scope(deps, &item)
        }
        "resolveItemWorkspace" => {
            let item = subject(deps, a(0))?;
            workspace_resolution::resolve_item_workspace(deps, &item)
        }
        "worksOnABranch" => {
            let item = subject(deps, a(0))?;
            workspace_resolution::works_on_a_branch(deps, &item).map(|branch| json!(branch))
        }
        "projectWorkspaceKind" => workspace_resolution::project_workspace_kind(deps, a(0)),
        "stepWorkspaceKind" => workspace_resolution::step_workspace_kind(deps, a(0), a(1)),
        "findReusableThread" => thread_reuse::find_reusable_thread(deps, a(0)),
        "itemFilesHash" => string(thread_reuse::item_files_hash(deps, &t(0))),
        "emptyItemFilesHash" => Ok(json!(thread_reuse::empty_item_files_hash())),
        "toolsChangedRefusal" => Ok(json!(thread_reuse::tools_changed_refusal(a(0), a(1)))),
        "staleAttachmentsRefusal" => Ok(json!(thread_reuse::stale_attachments_refusal(a(0)))),
        "followUpComments" => {
            build_dispatch_context::follow_up_comments(deps, &t(0), a(1), a(2)).map(Value::Array)
        }
        "gateRefusalLine" => dispatch_blockers::gate_refusal_line(a(0)),
        "touchesHoldLine" => string(dispatch_blockers::touches_hold_line(a(0))),
        "gateWords" => dispatch_blockers::gate_words(a(0))
            .map(|words| words.map_or(Value::Null, Value::String)),
        "blockerWords" => dispatch_blockers::blocker_words(a(0)),
        "unrunnableStepNote" => string(dispatch_blockers::unrunnable_step_note(&t(0), a(1))),
        "rerunRefusal" => string(dispatch_blockers::rerun_refusal(a(0), a(1))),
        "pullRequestHoldNote" => string(dispatch_blockers::pull_request_hold_note(&t(0), a(1))),
        "touchesHoldNote" => string(dispatch_blockers::touches_hold_note(&t(0), a(1))),
        "archivedAgentRefusal" => string(dispatch_blockers::archived_agent_refusal(a(0), &t(1))),
        "outOfProjectMentionRefusal" => {
            string(dispatch_blockers::out_of_project_mention_refusal(a(0)))
        }
        "outOfProjectDispatchRefusal" => {
            string(dispatch_blockers::out_of_project_dispatch_refusal(a(0)))
        }
        "outOfProjectRecoveryNote" => string(dispatch_blockers::out_of_project_recovery_note(
            a(0),
            &t(1),
            &t(2),
        )),
        "mentionDepthRefusal" => string(dispatch_blockers::mention_depth_refusal(a(0))),
        "resumeOutlook" => string(dispatch_blockers::resume_outlook(&t(0), a(1))),
        "stoppedByHandNote" => string(dispatch_blockers::stopped_by_hand_note(&t(0), a(1))),
        other => panic!("the supervisor's helpers have no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 67] = [
    "buildEligibilityInput",
    "buildTickInput",
    "tickOf",
    "dispatchBlockerOf",
    "dispatchedPlaces",
    "freezeLegacyDispatches",
    "touchesHoldsOf",
    "retryBackoffFor",
    "archivedProjectBlocker",
    "namedBlocker",
    "routeOverruns",
    "routeOverrunFor",
    "routeLimitComment",
    "routeResult",
    "handOffRefusal",
    "reportedResultKey",
    "resolveAndValidateMentions",
    "computeMentionDepth",
    "agentMentionChain",
    "writeAgentComment",
    "stepsOf",
    "latestCommentPerStep",
    "humanCommentsSince",
    "lastRunOf",
    "recordStop",
    "stopStands",
    "clearStop",
    "attemptLimitStop",
    "isAttemptLimitStop",
    "missingCriteriaRefusal",
    "parkedForMissingCriteria",
    "isMissingCriteriaAsk",
    "declaresNoCriteria",
    "noteDependencyRegression",
    "conversationActionFor",
    "rerunContract",
    "findPendingResponses",
    "newestParkedRun",
    "findPendingInterpretations",
    "workspaceFor",
    "stepPickedWorkspace",
    "skillRunScope",
    "resolveItemWorkspace",
    "worksOnABranch",
    "projectWorkspaceKind",
    "stepWorkspaceKind",
    "findReusableThread",
    "itemFilesHash",
    "emptyItemFilesHash",
    "toolsChangedRefusal",
    "staleAttachmentsRefusal",
    "followUpComments",
    "gateRefusalLine",
    "touchesHoldLine",
    "gateWords",
    "blockerWords",
    "unrunnableStepNote",
    "rerunRefusal",
    "pullRequestHoldNote",
    "touchesHoldNote",
    "archivedAgentRefusal",
    "outOfProjectMentionRefusal",
    "outOfProjectDispatchRefusal",
    "outOfProjectRecoveryNote",
    "mentionDepthRefusal",
    "resumeOutlook",
    "stoppedByHandNote",
];

#[test]
fn the_supervisor_s_helpers_do_what_the_typescript_helpers_do() {
    replay(None);
}

#[test]
fn the_supervisor_s_helpers_do_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-supervisor-parts.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-supervisor-parts.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        names,
        FUNCTIONS.into_iter().collect(),
        "the recording and the replay name the same functions"
    );
    let written: Vec<String> = recorded["written"]
        .as_array()
        .expect("written")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let (store, writer, clock, pushed, recorder) = store_for(&case["tables"]);
        let case_parity = parity.map(|parity| parity.case(case));
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            let now = recorded_call["now"].as_i64().expect("now");
            clock.set(now);
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let table = Table::new(
                recorded_call["asked"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            );
            let checked = case_parity
                .as_ref()
                .map(|case_parity| case_parity.checked(&store, &table));
            let unported: &dyn eo_shell::core::unported::Unported = match &checked {
                Some(checked) => checked,
                None => &table,
            };
            let answer = call(Deps::new(&store, unported), function, &args, now);
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            mine.insert(
                "fired".into(),
                Value::Array(recorder.take().iter().map(Fired::recorded).collect()),
            );
            assert!(
                pushed.0.lock().expect("pushes").is_empty(),
                "{what}: the helpers push nothing"
            );
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw", "fired"] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &written)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut their_names,
        );
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
        for table in &written {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 300, "a recording of {calls_made} calls");
}
