//! `supervisor/buildTickInput.ts`: the scheduler's input, assembled from the database for W7b's
//! native `tick` (`eo-engine`), and the explanations that read the same rows.
//!
//! Concurrency stays where the caller's `limits` put it (invariant 10): the caps and the one
//! exception, the roles none of them holds (`uncappedRoles`, EO-616 — the `system` agent a
//! person chose), are passed through untouched, never defaulted here. Needs-attention is derived
//! on every ask from what the rows say (invariant 6): a retry's backoff, a park, a hold, a place
//! in flight, a route past its limit; nothing here writes one down. The one write,
//! `freezeLegacyDispatches`, records a reading of runs from before the stamp once.
//!
//! The installed pack's two callbacks, `capacityKeyOf` and `dispatchGate`, are closures
//! ([`PackScheduling`]); the recordings answer them from tables, as W7b's do. The repo reads that
//! are not W7a's are asked through [`Unported`](crate::core::unported::Unported), and so are
//! `watchingUntil` and `watchesHeld` (`supervisor/watches.ts`, S2's).
//!
//! The answer is the TypeScript's input as JSON (a `Map` and a `Set` as rust/RULES.md's markers);
//! [`tick_input`] reads it into the engine's [`TickInput`] with the pack's closures on it.

use eo_engine::scheduler::{self, EligibilityInput, TickInput};
use serde_json::{Value, json};

use super::asked::{
    JsMap, JsSet, compare_ids, field, found, num, num_or_zero, object, same, spread,
};
use super::review_criteria::parked_for_missing_criteria;
use super::route_limits::route_overruns;
use crate::core::memory::js::{get, items, js_number, text, thrown};
use crate::core::store::{Outcome, Thrown, runs};
use crate::core::unported::Deps;

/// `CapacityKeyOf`: which capacity bucket an item's run consumes (a string, or `null` for none).
pub type CapacityKeyOf<'a> = &'a dyn Fn(&Value) -> Outcome<Value>;

/// `DispatchGate`: the pack's reason a step may not run against an item, or `null`.
pub type DispatchGate<'a> = &'a dyn Fn(&Value, &Value) -> Outcome<Value>;

/// `PackScheduling`: what the installed packs contribute to a scheduling decision (KAN-161).
/// Both absent is the core with no pack installed.
#[derive(Clone, Copy, Default)]
pub struct PackScheduling<'a> {
    pub capacity_key_of: Option<CapacityKeyOf<'a>>,
    pub dispatch_gate: Option<DispatchGate<'a>>,
}

/// What `buildEligibilityInput` is given beyond the database, defaults as the TypeScript's.
#[derive(Clone)]
pub struct Eligibility {
    pub paused: bool,
    pub now: f64,
    /// `perItemAttemptLimit`; `Infinity` by default.
    pub attempt_limit: f64,
    /// `WatchHold | null` (EO-457).
    pub watch_hold: Value,
    /// The roles `paused` does not hold (EO-615).
    pub pause_exempt_roles: JsSet,
}

impl Eligibility {
    pub fn new(paused: bool, now: f64) -> Self {
        Self {
            paused,
            now,
            attempt_limit: f64::INFINITY,
            watch_hold: Value::Null,
            pause_exempt_roles: JsSet::new(),
        }
    }
}

/// What `buildTickInput` adds: the caps, the trials-first guardrail and the uncapped roles.
#[derive(Clone)]
pub struct Tick {
    pub eligibility: Eligibility,
    /// `{ globalConcurrency, perAgentConcurrency, perRepositoryConcurrency }`.
    pub limits: Value,
    /// `trialsFirst` (EO-582).
    pub trials_first: bool,
    /// The roles none of the caps holds back (EO-616): nobody by default.
    pub uncapped_roles: JsSet,
}

/// `RETRY_BACKOFF_MS`: how long a failed run's retry waits, by the attempt that failed.
pub const RETRY_BACKOFF_MS: [f64; 3] = [30_000.0, 120_000.0, 480_000.0];

/// `retryBackoffFor(attempt)`: the last entry repeats past the end; none (`undefined`) for an
/// attempt that is not a whole number, as the TypeScript's index misses.
pub fn retry_backoff_for(attempt: f64) -> Option<f64> {
    // `Math.max` and `Math.min` carry a NaN through, as `clamp` does: it misses the index.
    let at = attempt.clamp(1.0, 3.0);
    if attempt.is_nan() || at.fract() != 0.0 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "1, 2 or 3"
    )]
    RETRY_BACKOFF_MS.get(at as usize - 1).copied()
}

fn ask_list(deps: Deps<'_>, function: &str, args: Vec<Value>) -> Outcome<Vec<Value>> {
    Ok(items(Some(&deps.ask(function, args)?)).to_vec())
}

fn touches(item: &Value) -> Outcome<bool> {
    let paths = dag_rs::port::touches_of(item.clone()).map_err(thrown)?;
    Ok(!items(Some(&paths)).is_empty())
}

/// The step each item is dispatched by: its own version's, else the live one it stands on.
struct Steps {
    by_item: JsMap,
    live: JsMap,
}

impl Steps {
    fn new(steps: &[Value], by_item: JsMap) -> Self {
        let mut live = JsMap::new();
        for step in steps {
            live.set(field(step, "id"), step.clone());
        }
        Self { by_item, live }
    }

    fn step_for(&self, item: &Value) -> Option<&Value> {
        self.by_item
            .get(&field(item, "id"))
            .filter(|step| !step.is_null())
            .or_else(|| {
                let step_id = field(item, "stepId");
                if step_id.is_null() {
                    None
                } else {
                    self.live.get(&step_id)
                }
            })
    }

    fn unfinished<'i>(&self, items: &'i [Value]) -> Vec<&'i Value> {
        items
            .iter()
            .filter(|item| {
                !self
                    .step_for(item)
                    .is_some_and(|step| get(step, "isTerminal") == Some(&Value::Bool(true)))
            })
            .collect()
    }
}

/// The items the scheduler may consider: unarchived, not mid-adoption, not on an archived project.
fn candidates(every_item: &[Value], moving: &JsSet, shelved: &JsSet) -> Vec<Value> {
    every_item
        .iter()
        .filter(|item| {
            let id = field(item, "id");
            matches!(get(item, "archivedAt"), Some(Value::Null))
                && !moving.has(&id)
                && !shelved.has(&id)
        })
        .cloned()
        .collect()
}

/// `buildEligibilityInput(db, paused, scheduling, now, attemptLimit, watchHold, pauseExemptRoles)`:
/// the half of `tick()`'s input that decides whether an item may be dispatched (EO-135).
pub fn build_eligibility_input(
    deps: Deps<'_>,
    scheduling: PackScheduling<'_>,
    given: &Eligibility,
) -> Outcome<Value> {
    let moving = JsSet::of(&deps.ask("itemsMidAdoption", Vec::new())?);
    let every_item = ask_list(deps, "listItemsIncludingArchived", Vec::new())?;
    let shelved = JsSet::of(&deps.ask("itemsOnArchivedProjects", Vec::new())?);
    let candidates = candidates(&every_item, &moving, &shelved);
    let steps = deps.ask("listPipelineSteps", Vec::new())?;
    let steps_by_item = deps.ask("stepsByItemVersion", vec![Value::Array(every_item.clone())])?;
    let lookup = Steps::new(items(Some(&steps)), JsMap::of(&steps_by_item));
    let edges = deps.ask("listAllDependencies", Vec::new())?;
    let arrivals = deps.ask("gateArrivals", vec![edges.clone()])?;
    let agents = deps.ask("listAgents", Vec::new())?;
    let active_runs = runs::list_active_runs(deps.store)?;
    let awaiting_input = scheduling_parks(deps)?;
    let held_item_ids = deps.ask("listHeldItemIds", Vec::new())?;
    let unfinished: Vec<Value> = lookup
        .unfinished(&candidates)
        .into_iter()
        .cloned()
        .collect();
    let (dispatched_in, claimed_in) =
        dispatched_places(deps, &unfinished, scheduling.capacity_key_of)?;
    let retry_after = retry_backoffs(deps, &candidates, given.now, given.attempt_limit)?;
    let watching_until = deps.ask(
        "watchingUntil",
        vec![
            Value::Array(candidates.clone()),
            Value::Null,
            js_number(given.now),
        ],
    )?;
    let watches_held = deps.ask(
        "watchesHeld",
        vec![
            Value::Array(candidates.clone()),
            Value::Null,
            given.watch_hold.clone(),
        ],
    )?;
    let mut route_limit_holds = JsMap::new();
    for (item_id, overrun) in route_overruns(deps, &candidates)? {
        route_limit_holds.set(item_id, overrun["hold"].clone());
    }
    Ok(object([
        ("items", Value::Array(candidates)),
        ("deps", edges),
        ("arrivals", arrivals),
        ("dependencyItems", Value::Array(every_item)),
        ("steps", steps),
        ("stepsByItem", steps_by_item),
        ("agents", agents),
        ("activeRuns", active_runs),
        ("awaitingInput", awaiting_input.to_json()),
        ("heldItemIds", held_item_ids),
        ("dispatchedIn", dispatched_in),
        ("claimedIn", claimed_in),
        ("retryAfter", retry_after.to_json()),
        ("watchingUntil", watching_until),
        ("watchesHeld", watches_held),
        ("routeLimitHolds", route_limit_holds.to_json()),
        ("paused", json!(given.paused)),
        ("pauseExemptRoles", given.pause_exempt_roles.to_json()),
    ]))
}

/// `dispatchedPlaces(db, items, capacityKeyOf)`: where each of `items` declaring `touches` is in
/// flight (EO-912), `{ dispatchedIn, claimedIn }` — proven places, and places only believed.
pub fn dispatched_places(
    deps: Deps<'_>,
    candidates: &[Value],
    capacity_key_of: Option<CapacityKeyOf<'_>>,
) -> Outcome<(Value, Value)> {
    let mut dispatched_in = JsMap::new();
    let mut claimed_in = JsMap::new();
    let mut touching = Vec::new();
    for item in candidates {
        if touches(item)? {
            touching.push(item);
        }
    }
    if touching.is_empty() {
        return Ok((dispatched_in.to_json(), claimed_in.to_json()));
    }
    let ids: Vec<Value> = touching.iter().map(|item| field(item, "id")).collect();
    let dispatches = JsMap::of(&deps.ask("listDispatches", vec![Value::Array(ids)])?);
    for item in touching {
        let Some(runs) = dispatches.get(&field(item, "id")) else {
            continue;
        };
        let mut proven = JsSet::new();
        let mut claimed = JsSet::new();
        for run in items(Some(runs)) {
            let basis = text(run, "basis");
            let places: Vec<Value> = if matches!(basis, Some("stamped" | "inferred")) {
                match get(run, "dispatchedIn") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(places) => items(Some(places)).to_vec(),
                }
            } else {
                match place_by_definition(
                    deps,
                    item,
                    &field(run, "stepId"),
                    &field(run, "action"),
                    capacity_key_of,
                )? {
                    Some(place) if !place.is_null() => vec![place],
                    _ => Vec::new(),
                }
            };
            for place in places {
                let place = if capacity_key_of.is_some() {
                    place
                } else {
                    json!("")
                };
                if basis == Some("stamped") {
                    proven.add(place);
                } else {
                    claimed.add(place);
                }
            }
        }
        for place in proven.iter() {
            claimed.delete(place);
        }
        if !proven.is_empty() {
            dispatched_in.set(field(item, "id"), proven.to_json());
        }
        if !claimed.is_empty() {
            claimed_in.set(field(item, "id"), claimed.to_json());
        }
    }
    Ok((dispatched_in.to_json(), claimed_in.to_json()))
}

/// `placeByDefinition(db, item, stepId, action, capacityKeyOf)`: the bucket, `null` for no shared
/// disk, or none where the run was not the step's own entry action.
fn place_by_definition(
    deps: Deps<'_>,
    item: &Value,
    step_id: &Value,
    action: &Value,
    capacity_key_of: Option<CapacityKeyOf<'_>>,
) -> Outcome<Option<Value>> {
    let as_dispatched = spread(item, [("stepId", step_id.clone())]);
    let step = found(deps.ask("stepForItem", vec![as_dispatched.clone()])?);
    let entry = step.map_or_else(eo_js::undefined_value, |step| field(&step, "entryAction"));
    if !same(&entry, action) {
        return Ok(None);
    }
    match capacity_key_of {
        Some(capacity_key_of) => capacity_key_of(&as_dispatched).map(Some),
        None => Ok(Some(json!(""))),
    }
}

/// `freezeLegacyDispatches(db, capacityKeyOf)`: reads, once, every run from before the stamp by
/// the item's own definition of its step, and writes the reading down (EO-912). How many it read.
pub fn freeze_legacy_dispatches(
    deps: Deps<'_>,
    capacity_key_of: Option<CapacityKeyOf<'_>>,
) -> Outcome<usize> {
    let legacy = ask_list(deps, "listLegacyDispatches", Vec::new())?;
    if legacy.is_empty() {
        return Ok(0);
    }
    deps.transaction(|| {
        let mut items_by_id: Vec<(Value, Option<Value>)> = Vec::new();
        let mut read = 0;
        for run in &legacy {
            let item_id = field(run, "itemId");
            if !items_by_id.iter().any(|(held, _)| same(held, &item_id)) {
                let item = deps.get_item(&eo_js::Js::of(&item_id).to_js_string())?;
                items_by_id.push((item_id.clone(), item));
            }
            let Some(Some(item)) = items_by_id
                .iter()
                .find(|(held, _)| same(held, &item_id))
                .map(|(_, item)| item.clone())
            else {
                continue;
            };
            let place = place_by_definition(
                deps,
                &item,
                &field(run, "stepId"),
                &field(run, "action"),
                capacity_key_of,
            )?;
            let places = match place {
                None => Value::Null,
                Some(Value::Null) => json!([]),
                Some(place) => json!([place]),
            };
            deps.ask("setInferredDispatch", vec![field(run, "id"), places])?;
            read += 1;
        }
        Ok(read)
    })
}

/// The engine's input for the overlap hold and the tick, its pack callbacks as closures.
fn eligibility_of<'a>(
    raw: &Value,
    scheduling: PackScheduling<'a>,
) -> Outcome<EligibilityInput<'a>> {
    let mut input: EligibilityInput<'a> =
        serde_json::from_value(raw.clone()).map_err(|error| Thrown(error.to_string()))?;
    if let Some(capacity_key_of) = scheduling.capacity_key_of {
        input.capacity_key_of = Some(Box::new(move |item: &Value| {
            capacity_key_of(item).map_err(|Thrown(said)| said)
        }));
    }
    if let Some(dispatch_gate) = scheduling.dispatch_gate {
        input.dispatch_gate = Some(Box::new(move |item: &Value, step: &Value| {
            dispatch_gate(item, step).map_err(|Thrown(said)| said)
        }));
    }
    Ok(input)
}

/// `touchesHoldsOf(db, listed, capacityKeyOf)`: each of `listed` the overlap hold keeps back
/// (EO-912), with its holder named — the engine's own `touchesHoldsOver`, over the tick's facts.
pub fn touches_holds_of(
    deps: Deps<'_>,
    listed: &[Value],
    capacity_key_of: Option<CapacityKeyOf<'_>>,
) -> Outcome<JsMap> {
    let mut holds = JsMap::new();
    let mut any = false;
    for item in listed {
        if touches(item)? {
            any = true;
            break;
        }
    }
    if !any {
        return Ok(holds);
    }
    let moving = JsSet::of(&deps.ask("itemsMidAdoption", Vec::new())?);
    let shelved = JsSet::of(&deps.ask("itemsOnArchivedProjects", Vec::new())?);
    let every_item = ask_list(deps, "listItemsIncludingArchived", Vec::new())?;
    let candidates = candidates(&every_item, &moving, &shelved);
    let candidate_ids: JsSet = candidates.iter().map(|item| field(item, "id")).collect();
    let steps = deps.ask("listPipelineSteps", Vec::new())?;
    let steps_by_item = deps.ask("stepsByItemVersion", vec![Value::Array(every_item.clone())])?;
    let lookup = Steps::new(items(Some(&steps)), JsMap::of(&steps_by_item));
    let edges = deps.ask("listAllDependencies", Vec::new())?;
    let arrivals = deps.ask("gateArrivals", vec![edges.clone()])?;
    let unfinished: Vec<Value> = lookup
        .unfinished(&candidates)
        .into_iter()
        .cloned()
        .collect();
    let (dispatched_in, claimed_in) = dispatched_places(deps, &unfinished, capacity_key_of)?;
    let raw = json!({
        "items": candidates,
        "deps": edges,
        "arrivals": arrivals,
        "dependencyItems": every_item,
        "steps": steps,
        "stepsByItem": steps_by_item,
        "dispatchedIn": dispatched_in,
        "claimedIn": claimed_in,
    });
    let input = eligibility_of(
        &raw,
        PackScheduling {
            capacity_key_of,
            dispatch_gate: None,
        },
    )?;
    let overlap = scheduler::touches_holds_over(&input).map_err(Thrown)?;
    let mut keys = JsMap::new();
    for item in &candidates {
        keys.set(field(item, "id"), field(item, "key"));
    }
    for item in listed {
        if !candidate_ids.has(&field(item, "id")) {
            continue;
        }
        let Some(hold) = overlap.hold_of(item).map_err(Thrown)? else {
            continue;
        };
        let holder = field(&hold, "holderId");
        let holder_key = keys.get(&holder).cloned().unwrap_or_else(|| holder.clone());
        let mut named = serde_json::Map::new();
        named.insert("kind".into(), json!("touches_overlap"));
        if let Value::Object(fields) = &hold {
            for (key, value) in fields {
                named.insert(key.clone(), value.clone());
            }
        }
        named.insert("holderKey".into(), holder_key);
        holds.set(field(item, "id"), Value::Object(named));
    }
    Ok(holds)
}

/// `retryBackoffs(db, items, now, attemptLimit)`: items whose last run failed and whose retry is
/// not due yet, with when it is.
fn retry_backoffs(
    deps: Deps<'_>,
    candidates: &[Value],
    now: f64,
    attempt_limit: f64,
) -> Outcome<JsMap> {
    let mut due = JsMap::new();
    let longest = RETRY_BACKOFF_MS[RETRY_BACKOFF_MS.len() - 1];
    let failures = ask_list(deps, "listRunsFailedSince", vec![js_number(now - longest)])?;
    if failures.is_empty() {
        return Ok(due);
    }
    let mut by_id = JsMap::new();
    for item in candidates {
        by_id.set(field(item, "id"), item.clone());
    }
    let mut steps = JsMap::new();
    for step in ask_list(deps, "listPipelineSteps", Vec::new())? {
        steps.set(field(&step, "id"), step);
    }
    for failed in &failures {
        let item_id = field(failed, "itemId");
        if due.has(&item_id) || matches!(get(failed, "endedAt"), Some(Value::Null)) {
            continue;
        }
        let attempt = num(failed, "attempt");
        if attempt >= attempt_limit {
            continue;
        }
        if desktop_supervisor_rs::port::is_sign_in_stop(field(failed, "error")).map_err(thrown)? {
            continue;
        }
        let Some(item) = by_id.get(&item_id) else {
            continue;
        };
        let step_id = field(item, "stepId");
        let step = if eo_js::Js::of(&step_id).truthy() {
            steps.get(&step_id)
        } else {
            None
        };
        let Some(step) = step else {
            continue;
        };
        if !same(&field(failed, "stepId"), &step_id)
            || !same(&field(step, "entryAction"), &field(failed, "action"))
        {
            continue;
        }
        if !matches!(get(step, "watch"), Some(Value::Null)) {
            continue;
        }
        let until = num(failed, "endedAt") + retry_backoff_for(attempt).unwrap_or(f64::NAN);
        if until <= now {
            continue;
        }
        let key = eo_js::Js::of(&item_id).to_js_string();
        let mut runs: Vec<Value> = ask_list(deps, "listRunsForItem", vec![item_id.clone()])?
            .into_iter()
            .filter(|run| {
                !(text(run, "status") == Some("awaiting_input")
                    && matches!(get(run, "threadId"), Some(Value::Null)))
            })
            .collect();
        eo_js::sort(&mut runs, |a, b| {
            let by_start = num_or_zero(a, "startedAt") - num_or_zero(b, "startedAt");
            if by_start != 0.0 && !by_start.is_nan() {
                return Ok(by_start);
            }
            Ok(compare_ids(&field(a, "id"), &field(b, "id")))
        })
        .map_err(thrown)?;
        if !runs
            .last()
            .is_some_and(|latest| same(&field(latest, "id"), &field(failed, "id")))
        {
            continue;
        }
        let moves = ask_list(deps, "listTransitionsForItem", vec![json!(key)])?;
        if moves
            .last()
            .is_some_and(|entered| num(entered, "ts") >= num(failed, "endedAt"))
        {
            continue;
        }
        due.set(item_id, js_number(until));
    }
    Ok(due)
}

/// `schedulingParks(db)`: the parked items the scheduler stands off — all but EO's own refusal to
/// review an item with no criteria, which the gate holds while there are none (EO-213).
fn scheduling_parks(deps: Deps<'_>) -> Outcome<JsSet> {
    let mut parked = JsSet::of(&deps.ask("listAwaitingInputItemIds", Vec::new())?);
    let members: Vec<Value> = parked.iter().cloned().collect();
    for item_id in members {
        if parked_for_missing_criteria(deps, &eo_js::Js::of(&item_id).to_js_string())? {
            parked.delete(&item_id);
        }
    }
    Ok(parked)
}

/// `archivedProjectBlocker(db, itemId)`: `{ kind: "project_archived", projectName }` where the
/// item's project has been put away (EO-347), else `null`.
pub fn archived_project_blocker(deps: Deps<'_>, item_id: &str) -> Outcome<Value> {
    Ok(
        match found(deps.ask("archivedProjectOf", vec![json!(item_id)])?) {
            Some(project) => {
                json!({ "kind": "project_archived", "projectName": field(&project, "name") })
            }
            None => Value::Null,
        },
    )
}

/// `namedBlocker(db, blocker)`: the scheduler's answer with an open dependency's and an overlap
/// holder's ids resolved to the names a person reads (EO-776, EO-912).
pub fn named_blocker(deps: Deps<'_>, blocker: &Value) -> Outcome<Value> {
    match text(blocker, "kind") {
        Some("touches_overlap") => {
            let holder = field(blocker, "holderId");
            let key = deps
                .get_item(&eo_js::Js::of(&holder).to_js_string())?
                .and_then(|item| get(&item, "key").cloned())
                .filter(|key| !key.is_null())
                .unwrap_or(holder);
            Ok(spread(blocker, [("holderKey", key)]))
        }
        Some("open_dependency") => {
            let depends_on = field(blocker, "dependsOnId");
            let dependency = deps.get_item(&eo_js::Js::of(&depends_on).to_js_string())?;
            let dependency_key = dependency
                .as_ref()
                .and_then(|item| get(item, "key").cloned())
                .filter(|key| !key.is_null())
                .unwrap_or_else(|| depends_on.clone());
            let now_at = match &dependency {
                None => Value::Null,
                Some(dependency) => found(deps.ask("stepForItem", vec![dependency.clone()])?)
                    .and_then(|step| get(&step, "name").cloned())
                    .unwrap_or(Value::Null),
            };
            let wait_step = field(blocker, "waitStepId");
            let gate_step_name = if wait_step.is_null() {
                Value::Null
            } else {
                found(deps.ask("getStep", vec![wait_step])?)
                    .and_then(|step| get(&step, "name").cloned())
                    .unwrap_or(Value::Null)
            };
            Ok(spread(
                blocker,
                [
                    ("dependencyKey", dependency_key),
                    ("nowAt", now_at),
                    ("gateStepName", gate_step_name),
                ],
            ))
        }
        _ => Ok(blocker.clone()),
    }
}

/// `buildTickInput(db, limits, paused, scheduling, now, attemptLimit, watchHold, trialsFirst,
/// pauseExemptRoles, uncappedRoles)`: `tick()`'s whole input.
pub fn build_tick_input(
    deps: Deps<'_>,
    scheduling: PackScheduling<'_>,
    given: &Tick,
) -> Outcome<Value> {
    let eligibility = build_eligibility_input(deps, scheduling, &given.eligibility)?;
    let first_in_line = if given.trials_first {
        deps.ask("trialItemsInRunningLoops", Vec::new())?
    } else {
        eo_js::undefined_value()
    };
    Ok(spread(
        &eligibility,
        [
            ("limits", given.limits.clone()),
            ("uncappedRoles", given.uncapped_roles.to_json()),
            ("firstInLine", first_in_line),
        ],
    ))
}

/// The engine's [`TickInput`] from [`build_tick_input`]'s answer, with the pack's callbacks.
pub fn tick_input<'a>(raw: &Value, scheduling: PackScheduling<'a>) -> Outcome<TickInput<'a>> {
    let mut input: TickInput<'a> =
        serde_json::from_value(raw.clone()).map_err(|error| Thrown(error.to_string()))?;
    input.eligibility = eligibility_of(raw, scheduling)?;
    Ok(input)
}

/// `tick(buildTickInput(...))`, as the supervisor's tick asks it: the dispatches, as JSON.
pub fn tick_of(deps: Deps<'_>, scheduling: PackScheduling<'_>, given: &Tick) -> Outcome<Value> {
    let raw = build_tick_input(deps, scheduling, given)?;
    let input = tick_input(&raw, scheduling)?;
    let dispatches = scheduler::tick(&input).map_err(Thrown)?;
    serde_json::to_value(dispatches).map_err(|error| Thrown(error.to_string()))
}

/// `hasDispatchableItem(buildEligibilityInput(...))` (EO-577): whether any item waits for nothing
/// but a slot, as the quiet chats' review asks before it takes one (S10b).
pub fn has_dispatchable_item_of(
    deps: Deps<'_>,
    scheduling: PackScheduling<'_>,
    given: &Eligibility,
) -> Outcome<bool> {
    let raw = build_eligibility_input(deps, scheduling, given)?;
    let input = eligibility_of(&raw, scheduling)?;
    scheduler::has_dispatchable_item(&input).map_err(Thrown)
}

/// What EO says about one item, as `dispatchBlockerFor` asks it: the project's reason first, then
/// the scheduler's (`dispatchBlocker` over `buildEligibilityInput`), named.
pub fn dispatch_blocker_of(
    deps: Deps<'_>,
    scheduling: PackScheduling<'_>,
    given: &Eligibility,
    item_id: &str,
) -> Outcome<Value> {
    let archived = archived_project_blocker(deps, item_id)?;
    if !archived.is_null() {
        return Ok(archived);
    }
    let raw = build_eligibility_input(deps, scheduling, given)?;
    let input = eligibility_of(&raw, scheduling)?;
    let blocker = scheduler::dispatch_blocker(&input, &json!(item_id)).map_err(Thrown)?;
    match blocker {
        None => Ok(Value::Null),
        Some(blocker) => named_blocker(deps, &blocker),
    }
}
