//! When a scope's memory is consolidated, backs off after a failure, and is stuck
//! (`memory/consolidation.ts`, EO-480/EO-577/EO-596): the decisions the consolidator's schedule
//! asks. The consolidations themselves are side calls, and W7d's.

use serde_json::{Value, json};

use crate::core::store::Outcome;
use crate::core::unported::Deps;

use super::js::{get, iso_string, items, js_number, locale_number, number, text, truthy};

/// `CONSOLIDATION_BACKOFF_MS`: an hour, four hours, a day.
pub const CONSOLIDATION_BACKOFF_MS: [f64; 3] = [3_600_000.0, 14_400_000.0, 86_400_000.0];
/// `CONSOLIDATION_STUCK_AFTER`.
pub const CONSOLIDATION_STUCK_AFTER: usize = 3;
/// `CONSOLIDATION_BUDGET_RETRY_MS`.
pub const CONSOLIDATION_BUDGET_RETRY_MS: f64 = 1_800_000.0;
/// `CONSOLIDATION_CHANGED_RETRY_MS`.
pub const CONSOLIDATION_CHANGED_RETRY_MS: f64 = 60_000.0;
/// `CONSOLIDATION_PAUSED_REASON`.
pub const CONSOLIDATION_PAUSED_REASON: &str = "paused";
/// `CONSOLIDATION_DEFERRED_REASON`.
pub const CONSOLIDATION_DEFERRED_REASON: &str = "deferred";
// recorded-literal: MEMORY_CONSOLIDATION_INTERVAL_MS from @eo/core
const MEMORY_CONSOLIDATION_INTERVAL_MS: f64 = 86_400_000.0;
// recorded-literal: MEMORY_CONSOLIDATION_MIN_RUNS from @eo/core
const MEMORY_CONSOLIDATION_MIN_RUNS: f64 = 5.0;

/// Whether a failure is the backend's or the answer's, rather than a wait for something else.
fn counts_as_failure(reason: Option<&Value>) -> bool {
    !matches!(
        reason.and_then(Value::as_str),
        Some("budget" | "changed" | CONSOLIDATION_PAUSED_REASON | CONSOLIDATION_DEFERRED_REASON)
    )
}

fn failures_since(state: &Value) -> &[Value] {
    items(get(state, "failuresSince"))
}

/// `consecutiveFailures(state)`: the failures in a row since the last consolidation that was not
/// one, newest first, that back the scope off.
pub fn consecutive_failures(state: &Value) -> Vec<Value> {
    failures_since(state)
        .iter()
        .filter(|failure| counts_as_failure(get(failure, "reason")))
        .cloned()
        .collect()
}

/// `retryAt(state)`: when a scope whose last consolidation failed may be tried again, or `null`.
pub fn retry_at(state: &Value) -> Value {
    js_number_or_null(retry_at_ms(state))
}

fn js_number_or_null(at: Option<f64>) -> Value {
    at.map_or(Value::Null, js_number)
}

fn retry_at_ms(state: &Value) -> Option<f64> {
    let last = failures_since(state).first()?;
    let finished = number(last, "finishedAt");
    if text(last, "reason") == Some("budget") {
        return Some(finished + CONSOLIDATION_BUDGET_RETRY_MS);
    }
    if !counts_as_failure(get(last, "reason")) {
        return Some(finished + CONSOLIDATION_CHANGED_RETRY_MS);
    }
    let failures = consecutive_failures(state).len();
    let step = CONSOLIDATION_BACKOFF_MS.len().min(failures);
    Some(
        finished
            + step
                .checked_sub(1)
                .and_then(|at| CONSOLIDATION_BACKOFF_MS.get(at))
                .copied()
                .unwrap_or(f64::NAN),
    )
}

/// `stuckNoticeOwed(state)`: the failure a "stuck" message is owed for, or `null`.
pub fn stuck_notice_owed(state: &Value) -> Value {
    if failures_since(state)
        .iter()
        .any(|failure| truthy(failure, "stuckNoticed"))
    {
        return Value::Null;
    }
    let failures = consecutive_failures(state);
    if failures.len() >= CONSOLIDATION_STUCK_AFTER {
        failures.into_iter().next().unwrap_or(Value::Null)
    } else {
        Value::Null
    }
}

/// `stuckNoticeBody(input)`: the message a person is sent about a stuck scope.
pub fn stuck_notice_body(input: &Value) -> String {
    let tally = get(input, "tally").unwrap_or(&Value::Null);
    let entries = number(tally, "agentEntries") + number(tally, "personEntries");
    let chars = number(tally, "agentChars") + number(tally, "personChars");
    let last = get(input, "last").unwrap_or(&Value::Null);
    let reason = get(last, "reason")
        .filter(|reason| !reason.is_null())
        .map_or_else(|| "error".into(), super::js::to_string);
    let note = if truthy(last, "note") {
        format!(" — {}", super::js::string(last, "note"))
    } else {
        String::new()
    };
    let mut lines = vec![
        format!(
            "Memory consolidation of {} is stuck: it has failed {} times in a row.",
            super::js::string(input, "scopeLabel"),
            super::js::string(input, "failures")
        ),
        String::new(),
        format!(
            "- **Holds:** {} entries, {} characters.",
            eo_js::number_to_string(entries),
            locale_number(chars)
        ),
        format!("- **Last failure:** `{reason}`{note}"),
    ];
    if let Some(at) = get(input, "retryAt").filter(|at| !at.is_null()) {
        let iso = iso_string(eo_js::Js::of(at).to_number()).replace('T', " ");
        lines.push(format!(
            "- **Next attempt:** {} UTC, and a day apart after that until one succeeds.",
            iso.chars().take(16).collect::<String>()
        ));
    }
    lines.extend([
        String::new(),
        "The scope keeps working as it is: agents are still given its memory and can still write to it, and no delivery waits on this. This message is not repeated until a consolidation of the scope succeeds, which resolves it.".into(),
    ]);
    lines.join("\n")
}

/// `failedSinceSettled(state)`: the newest failure came after the scope was last settled.
pub fn failed_since_settled(state: &Value) -> bool {
    let Some(failed) = failures_since(state).first() else {
        return false;
    };
    match get(state, "settled").filter(|settled| !settled.is_null()) {
        Some(settled) => number(failed, "finishedAt") >= number(settled, "at"),
        None => false,
    }
}

/// `consolidationDue(input)`: what the schedule should do about one scope now, its two
/// callbacks asked through `deps` (`runsDeliveredSince`, `newEntries`).
pub fn consolidation_due(deps: Deps<'_>, input: &Value) -> Outcome<Value> {
    let none = || json!({ "kind": "none" });
    let schedule = || json!({ "kind": "consolidate", "trigger": "schedule" });
    let tally = get(input, "tally").unwrap_or(&Value::Null);
    let state = get(input, "state").unwrap_or(&Value::Null);
    let now = number(input, "now");
    if truthy(state, "running") {
        return Ok(none());
    }
    if let Some(retry) = retry_at_ms(state)
        && now < retry
    {
        return Ok(none());
    }
    if number(tally, "agentEntries") == 0.0 {
        return Ok(none());
    }
    let new_entries =
        || -> Outcome<f64> { Ok(eo_js::Js::of(&deps.ask("newEntries", Vec::new())?).to_number()) };
    if failed_since_settled(state) {
        let trigger = failures_since(state)
            .first()
            .and_then(|failure| text(failure, "trigger"));
        if trigger != Some("cap") {
            if trigger == Some("manual") {
                return Ok(json!({ "kind": "consolidate", "trigger": "manual" }));
            }
            return Ok(if new_entries()? > 0.0 {
                schedule()
            } else {
                none()
            });
        }
    }
    let since = get(state, "lastConsolidatedAt")
        .filter(|at| !at.is_null())
        .or_else(|| get(tally, "oldestAgentAt"))
        .filter(|at| !at.is_null());
    let Some(since) = since else {
        return Ok(none());
    };
    let since_ms = eo_js::Js::of(since).to_number();
    if now - since_ms <= MEMORY_CONSOLIDATION_INTERVAL_MS {
        return Ok(none());
    }
    let delivered = deps.ask("runsDeliveredSince", vec![since.clone()])?;
    if eo_js::Js::of(&delivered).to_number() < MEMORY_CONSOLIDATION_MIN_RUNS {
        return Ok(none());
    }
    Ok(if new_entries()? > 0.0 {
        schedule()
    } else {
        none()
    })
}

/// `containerDoneDue(input)`: whether a container scope is due its `container_done`
/// consolidation (EO-596).
pub fn container_done_due(input: &Value) -> bool {
    let tally = get(input, "tally").unwrap_or(&Value::Null);
    let state = get(input, "state").unwrap_or(&Value::Null);
    let Some(finished) = get(input, "finishedAt").filter(|at| !at.is_null()) else {
        return false;
    };
    if number(tally, "agentEntries") == 0.0 || truthy(state, "running") {
        return false;
    }
    let finished = eo_js::Js::of(finished).to_number();
    if let Some(restored) = get(input, "restoredAt").filter(|at| !at.is_null())
        && eo_js::Js::of(restored).to_number() >= finished
    {
        return false;
    }
    retry_at_ms(state).is_none_or(|retry| number(input, "now") >= retry)
}
