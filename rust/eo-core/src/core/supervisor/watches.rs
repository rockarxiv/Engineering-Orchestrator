//! `watches.ts`: keep checking, the host's half (EO-456) — where a watch's facts are read for the
//! engine to decide from: the watch for an item's current stay, the quiet checks' one run per stay
//! (EO-618), who is held between checks and while EO is offline or just woke (EO-457), the
//! round-trip count, who a watch that gave up tells, and the card's and page's view (EO-699).
//!
//! The run and its `output` lines are the store's (W7a). The watch rows, the moves and the
//! comments read for the round trips (`itemWatchesRepo`, `transitionsRepo`,
//! `listCommentsForItem`) and the project's owner (`ownerOfItem`) are asked through [`Deps`]
//! until they are ported. The checks in flight are the
//! supervisor's memory ([`ChecksInFlight`]), one per database as the `WeakMap` kept them.

use std::cell::RefCell;
use std::collections::HashSet;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::core::store::{Outcome, Thrown, run_events, runs};
use crate::core::unported::{Deps, is_undefined};

/// The reason on a transition a watch made (EO-456).
pub const WATCH_ROUTED_REASON: &str = "a step that keeps checking reported a result";
/// The reason on a move a watch made because its workspace could not confirm the check.
pub const WATCH_VERIFICATION_FAILED_REASON: &str =
    "a step that keeps checking reported a result its workspace could not confirm";
/// How long after a wake no watch is checked (EO-457).
pub const WAKE_GRACE_MS: f64 = 60_000.0;

/// A callback naming the step an item stands on (`stepFor`), `None` for none.
pub type StepFor<'a> = &'a dyn Fn(&Value) -> Outcome<Option<Value>>;

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|found| !found.is_null() && !is_undefined(found))
}

fn text(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

fn number(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(f64::NAN)
}

/// `{ id, stepId }` of an item, as `watchStayOf` is handed it.
fn stay_subject(item: &Value) -> Value {
    item.clone()
}

/// `watchArrival(db, item)`: the move that brought the item onto the step it stands on.
pub fn watch_arrival(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    deps.ask("watchStayOf", vec![stay_subject(item)])
}

/// `currentWatch(db, item, stepId)`: the item's watch on this step, if it is the watch for the
/// item's current stay there.
pub fn current_watch(deps: Deps<'_>, item: &Value, step_id: &str) -> Outcome<Option<Value>> {
    let row = deps.find(
        "getItemWatch",
        vec![
            item.get("id").cloned().unwrap_or(Value::Null),
            json!(step_id),
        ],
    )?;
    let Some(row) = row else {
        return Ok(None);
    };
    if item.get("stepId").and_then(Value::as_str) != Some(step_id) {
        return Ok(None);
    }
    let arrival = watch_arrival(deps, item)?;
    Ok((row.get("initiationId") == Some(&arrival)).then_some(row))
}

/// `waitingLine(detail)`.
pub fn waiting_line(detail: &str) -> String {
    if detail.trim_matches(eo_js::is_js_whitespace).is_empty() {
        "Still waiting.".into()
    } else {
        detail.to_owned()
    }
}

/// The first `n` characters of an ASCII-ish id (`slice(0, n)`, counted in code units).
fn units(text: &str, from: usize, to: usize) -> String {
    let all: Vec<u16> = text.encode_utf16().collect();
    let end = to.min(all.len());
    let start = from.min(end);
    String::from_utf16_lossy(&all[start..end])
}

/// `quietRunId(itemId, stay)`: the id of the run holding one stay's quiet checks, worked out
/// from the stay rather than minted.
pub fn quiet_run_id(item_id: &str, stay: &str) -> String {
    let source = if stay.starts_with("initial:") {
        item_id
    } else {
        stay
    };
    let began = units(&source.replace('-', ""), 0, 12);
    let digest = Sha256::digest(format!("quiet-checks:{item_id}:{stay}").as_bytes());
    let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-7{}-8{}-{}",
        units(&began, 0, 8),
        units(&began, 8, 12),
        &hash[0..3],
        &hash[3..6],
        &hash[6..18]
    )
}

/// `recordQuietCheck(db, check)`: one `output` line on the run holding this stay's quiet checks,
/// which the first of them makes. `{ run, created }`.
pub fn record_quiet_check(deps: Deps<'_>, check: &Value) -> Outcome<Value> {
    let item_id = text(check.get("itemId"));
    let stay = text(check.get("stay"));
    let id = quiet_run_id(item_id, stay);
    let existing = runs::get_run(deps.store, &id)?;
    let created = existing.is_none();
    let run = match existing {
        Some(run) => run,
        None => {
            let mut input = Map::new();
            input.insert("id".into(), json!(id));
            input.insert("itemId".into(), json!(item_id));
            input.insert("agentId".into(), Value::Null);
            input.insert(
                "action".into(),
                check.get("action").cloned().unwrap_or(Value::Null),
            );
            input.insert(
                "stepId".into(),
                check.get("stepId").cloned().unwrap_or(Value::Null),
            );
            if let Some(dispatched_in) = present(check.get("dispatchedIn")) {
                input.insert("dispatchedIn".into(), dispatched_in.clone());
            }
            input.insert("status".into(), json!("succeeded"));
            input.insert(
                "provider".into(),
                check.get("provider").cloned().unwrap_or(Value::Null),
            );
            runs::create_run(deps.store, &Value::Object(input))?
        }
    };
    let run_id = text(run.get("id")).to_owned();
    run_events::append_run_event_at(
        deps.store,
        &run_id,
        &json!({ "seq": check.get("leasedAt"), "ts": check.get("at") }),
        &json!("output"),
        &json!({ "type": "output", "text": waiting_line(text(check.get("detail"))) }),
    )?;
    let run = runs::update_run(deps.store, &run_id, &json!({ "endedAt": check.get("at") }))?;
    Ok(json!({ "run": run, "created": created }))
}

/// `hasQuietCheck(db, itemId, stay)`.
pub fn has_quiet_check(deps: Deps<'_>, item_id: &str, stay: &str) -> Outcome<bool> {
    Ok(runs::get_run(deps.store, &quiet_run_id(item_id, stay))?.is_some())
}

/// `watchGiveUpAt(settings, startedAt)`. A deadline the settings cannot make (`NaN`, from a
/// watch with no `giveUpAfterHours` key at all) is `null`: it compares as never, as `NaN` does,
/// and `null` is what `NaN` becomes on its way to a window.
fn give_up_at(settings: &Value, started_at: f64) -> Outcome<Value> {
    Ok(
        watch_rs::port::watch_give_up_at(settings.clone(), started_at)
            .map_err(Thrown)?
            .filter(|at| !at.is_nan())
            .map_or(Value::Null, eo_js::number_value),
    )
}

/// `watchingUntil(db, items, stepFor, now)`: items held between checks, with when the next check
/// is due and when the watch gives up, as a `Map` (`{"$map": [[id, { nextCheckAt, giveUpAt }]..]}`).
pub fn watching_until(
    deps: Deps<'_>,
    items: &[Value],
    step_for: StepFor<'_>,
    now: f64,
) -> Outcome<Value> {
    let mut held: Vec<Value> = Vec::new();
    let watches: Vec<Value> = deps
        .ask("listItemWatches", Vec::new())?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|watch| number(watch.get("nextCheckAt")) > now)
        .cloned()
        .collect();
    if watches.is_empty() {
        return Ok(json!({ "$map": held }));
    }
    for watch in watches {
        // The last item with an id wins, as `new Map(items.map(...))` keeps it.
        let Some(item) = items
            .iter()
            .rev()
            .find(|item| item.get("id") == watch.get("itemId"))
        else {
            continue;
        };
        if item.get("stepId") != watch.get("stepId") {
            continue;
        }
        let Some(settings) = step_for(item)?.and_then(|step| present(step.get("watch")).cloned())
        else {
            continue;
        };
        let give_up = give_up_at(&settings, number(watch.get("startedAt")))?;
        if give_up.as_f64().is_some_and(|at| at <= now) {
            continue;
        }
        if watch.get("initiationId") != Some(&watch_arrival(deps, item)?) {
            continue;
        }
        let id = item.get("id").cloned().unwrap_or(Value::Null);
        let entry = json!({ "nextCheckAt": watch.get("nextCheckAt"), "giveUpAt": give_up });
        match held.iter_mut().find(|pair| pair[0] == id) {
            Some(pair) => pair[1] = entry,
            None => held.push(json!([id, entry])),
        }
    }
    Ok(json!({ "$map": held }))
}

/// `watchHold(online, lastWakeAt, now)`: whether checks are held right now, and why; `null` when
/// checks may run.
pub fn watch_hold(online: bool, last_wake_at: Option<f64>, now: f64) -> Value {
    if !online {
        return json!({ "reason": "offline" });
    }
    if let Some(woke) = last_wake_at
        && now < woke + WAKE_GRACE_MS
    {
        return json!({ "reason": "waking", "until": eo_js::number_value(woke + WAKE_GRACE_MS) });
    }
    Value::Null
}

/// `watchesHeld(items, stepFor, hold)`: every item a hold keeps from being checked, as a `Map`.
pub fn watches_held(items: &[Value], step_for: StepFor<'_>, hold: &Value) -> Outcome<Value> {
    let mut held: Vec<Value> = Vec::new();
    if hold.is_null() {
        return Ok(json!({ "$map": held }));
    }
    for item in items {
        if present(item.get("previewAt")).is_some() {
            continue;
        }
        let Some(step) = step_for(item)? else {
            continue;
        };
        let kind = step.get("type").and_then(Value::as_str);
        if present(step.get("watch")).is_none()
            || (kind != Some("builtin") && kind != Some("module"))
        {
            continue;
        }
        let id = item.get("id").cloned().unwrap_or(Value::Null);
        match held.iter_mut().find(|pair| pair[0] == id) {
            Some(pair) => pair[1] = hold.clone(),
            None => held.push(json!([id, hold])),
        }
    }
    Ok(json!({ "$map": held }))
}

/// `watchRoundTrips(db, itemId)`: how many times watches have sent this item to another step
/// since a person last said anything on it.
pub fn watch_round_trips(deps: Deps<'_>, item_id: &str) -> Outcome<usize> {
    let comments = deps.ask("listCommentsForItem", vec![json!(item_id)])?;
    let last_human = comments
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|comment| comment.get("authorType").and_then(Value::as_str) == Some("human"))
        .fold(f64::NEG_INFINITY, |latest, comment| {
            let at = number(comment.get("createdAt"));
            if at.is_nan() || latest.is_nan() {
                f64::NAN
            } else {
                latest.max(at)
            }
        });
    Ok(deps
        .ask("listTransitionsForItem", vec![json!(item_id)])?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|transition| {
            let reason = transition.get("reason").and_then(Value::as_str);
            reason.is_some_and(|reason| {
                reason == WATCH_ROUTED_REASON || reason == WATCH_VERIFICATION_FAILED_REASON
            }) && number(transition.get("ts")) > last_human
        })
        .count())
}

/// `ownerMention(db, item)`: who a watch that gave up tells.
pub fn owner_mention(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    let person = match present(item.get("assigneeId")) {
        Some(assignee) => Some(assignee.clone()),
        None => match deps.find(
            "ownerOfItem",
            vec![item.get("id").cloned().unwrap_or(Value::Null)],
        )? {
            Some(owner) => Some(owner),
            None => present(item.get("createdBy")).cloned(),
        },
    };
    Ok(match person {
        None => json!({ "type": "human" }),
        Some(person) => json!({ "type": "human", "personId": person }),
    })
}

/// The items whose check is running right now (EO-699), in memory on purpose.
#[derive(Default)]
pub struct ChecksInFlight(RefCell<HashSet<String>>);

/// Every check a supervisor in this process is running, mirrored from each [`ChecksInFlight`]: what
/// the board and the item page read where the core answers them whole, with no backend whose
/// memory would hold it (rust/W8.md LF-1, `ported::items`).
static RUNNING: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

impl ChecksInFlight {
    /// `markCheckInFlight(db, itemId, running)`.
    pub fn mark(&self, item_id: &str, running: bool) {
        let mut items = self.0.borrow_mut();
        let mut mirrored = RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if running {
            items.insert(item_id.to_owned());
            mirrored.insert(item_id.to_owned());
        } else {
            items.remove(item_id);
            mirrored.remove(item_id);
        }
    }

    /// The checks every supervisor in this process is running now, as one set.
    pub fn running() -> Self {
        let mirrored = RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Self(RefCell::new(mirrored.iter().cloned().collect()))
    }

    fn is_in_flight(&self, item_id: &str) -> bool {
        self.0.borrow().contains(item_id)
    }
}

fn watch_view_of(checks: &ChecksInFlight, watch: &Value, settings: &Value) -> Outcome<Value> {
    let field = |key: &str| watch.get(key).cloned().unwrap_or(Value::Null);
    Ok(json!({
        "stepId": field("stepId"),
        "startedAt": field("startedAt"),
        "lastCheckedAt": field("lastCheckedAt"),
        "nextCheckAt": field("nextCheckAt"),
        "giveUpAt": give_up_at(settings, number(watch.get("startedAt")))?,
        "checks": field("checks"),
        "consecutiveFailures": field("consecutiveFailures"),
        "lastError": field("lastError"),
        "checking": checks.is_in_flight(text(watch.get("itemId"))),
    }))
}

/// `itemWatchView(db, item, step)`: the item's watch as the item page draws it, or `null`.
pub fn item_watch_view(
    deps: Deps<'_>,
    checks: &ChecksInFlight,
    item: &Value,
    step: Option<&Value>,
) -> Outcome<Value> {
    let Some(step) = step.filter(|step| !step.is_null() && !is_undefined(step)) else {
        return Ok(Value::Null);
    };
    let settings = step
        .get("watch")
        .cloned()
        .unwrap_or_else(eo_js::undefined_value);
    if settings.is_null() || item.get("stepId") != step.get("id") {
        return Ok(Value::Null);
    }
    let step_id = text(step.get("id")).to_owned();
    match current_watch(deps, item, &step_id)? {
        None => Ok(Value::Null),
        Some(watch) => watch_view_of(checks, &watch, &settings),
    }
}

/// `currentWatchViews(db, items, stepOf)`: the watch on each listed item's current step, as its
/// card draws it, as a `Map`.
pub fn current_watch_views(
    deps: Deps<'_>,
    checks: &ChecksInFlight,
    items: &[Value],
    step_of: StepFor<'_>,
) -> Outcome<Value> {
    let mut views: Vec<Value> = Vec::new();
    let mut watching: Vec<(Value, Value, Value)> = Vec::new();
    for item in items {
        let Some(settings) = step_of(item)?.and_then(|step| present(step.get("watch")).cloned())
        else {
            continue;
        };
        let id = item.get("id").cloned().unwrap_or(Value::Null);
        match watching.iter_mut().find(|(each, _, _)| *each == id) {
            Some(slot) => *slot = (id, item.clone(), settings),
            None => watching.push((id, item.clone(), settings)),
        }
    }
    if watching.is_empty() {
        return Ok(json!({ "$map": views }));
    }
    let ids: Vec<Value> = watching.iter().map(|(id, _, _)| id.clone()).collect();
    let rows = deps.ask(
        "listItemWatchesOnCurrentSteps",
        vec![Value::Array(ids.clone())],
    )?;
    let rows = rows.as_array().map(Vec::as_slice).unwrap_or_default();
    if rows.is_empty() {
        return Ok(json!({ "$map": views }));
    }
    let entries = deps.ask("stepEntryTransitionIds", vec![Value::Array(ids)])?;
    let entries = entries
        .get("$map")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for row in rows {
        let Some((_, item, settings)) = watching
            .iter()
            .find(|(id, _, _)| Some(id) == row.get("itemId"))
        else {
            continue;
        };
        let stay = entries
            .iter()
            .find(|entry| entry.get(0) == row.get("itemId"))
            .and_then(|entry| entry.get(1))
            .filter(|stay| !stay.is_null())
            .cloned()
            .unwrap_or_else(|| {
                json!(format!(
                    "initial:{}:{}",
                    text(item.get("id")),
                    eo_js::Js::opt(item.get("stepId")).to_js_string()
                ))
            });
        if row.get("initiationId") != Some(&stay) {
            continue;
        }
        let view = watch_view_of(checks, row, settings)?;
        let id = row.get("itemId").cloned().unwrap_or(Value::Null);
        match views.iter_mut().find(|pair| pair[0] == id) {
            Some(pair) => pair[1] = view,
            None => views.push(json!([id, view])),
        }
    }
    Ok(json!({ "$map": views }))
}
