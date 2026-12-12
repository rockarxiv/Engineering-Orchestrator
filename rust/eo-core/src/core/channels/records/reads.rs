//! The reads of W8 C2: `items:earlierComments`, `items:waitSteps`, `mentions:open`
//! (`domainQueries.ts`, over [`crate::ported::items`]), `runs:summary` (`runAnalysis.ts`, over
//! [`crate::ported::runs`]), `costs:getDaily` (`costHandlers.ts`) and `guards:runMemory`
//! (`process/runScope.ts`'s `runMemoryFacts`).
//!
//! The day `costs:getDaily` and `runs:summary` count in is the machine's local day, read where
//! the daily budget reads it ([`crate::core::jobs::item::local_zone`]).

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::items;

/// A `ported` read (`Result<T, String>`) on the core's store, its error the handler's throw.
fn on<T>(
    store: &Store,
    read: impl FnOnce(&rusqlite::Connection) -> Result<T, String>,
) -> Outcome<T> {
    store
        .read(|connection| Ok(read(connection)))?
        .map_err(Thrown)
}

/// `getEarlierItemComments(db, input)`.
pub(crate) fn earlier_comments(store: &Store, asked: &items::EarlierComments) -> Outcome<Value> {
    on(store, |connection| {
        items::earlier_comments(connection, asked)
    })
}

/// `listWaitSteps(db, { itemId })`.
pub fn wait_steps(store: &Store, item_id: &str) -> Outcome<Value> {
    on(store, |connection| items::wait_steps(connection, item_id))
}

/// `openMentionsCommand(db, payload)`.
pub(crate) fn open_mentions(store: &Store, acting: &items::ActingOnly) -> Outcome<Value> {
    on(store, |connection| {
        items::open_mentions_list(connection, acting)
    })
}

/// `summariseRuns(db, request)`.
pub(crate) fn runs_summary(
    store: &Store,
    request: &crate::ported::runs::SummaryRequest,
) -> Outcome<Value> {
    on(store, |connection| {
        crate::ported::runs::summarise_runs(connection, request)
    })
}

/// `costs:getDaily`'s payload: `{ date?: string }`.
pub fn daily_payload(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    match fields.get("date") {
        None => Ok(None),
        Some(Value::String(date)) => Ok(Some(date.clone())),
        Some(other) => Err(vec![crate::ported::expected("string", Some(other))]),
    }
}

/// `Number(text)`, for the parts of a date key: blank is 0, anything else not a decimal or
/// hexadecimal number is `NaN`.
fn js_number_of(text: &str) -> f64 {
    let trimmed = crate::ported::js_trim(text);
    if trimmed.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = trimmed.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let decimal = trimmed
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    if decimal {
        trimmed.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `startOfDayForKey(dateKey)`: midnight of the local day `year-month-day` names, as `new
/// Date(year, month - 1, day)` reads it (a month or day past its end rolls on; `NaN` where a part
/// is no number).
pub fn start_of_day_for_key(date_key: &str) -> f64 {
    let mut parts = date_key.split('-').map(js_number_of);
    let year = parts.next().unwrap_or(f64::NAN);
    let month = parts.next().unwrap_or(1.0);
    let day = parts.next().unwrap_or(1.0);
    if !(year.is_finite() && month.is_finite() && day.is_finite()) {
        return f64::NAN;
    }
    let zone = crate::core::jobs::item::local_zone();
    desktop_schedule_rs::port::instant_of_zoned(
        json!({ "year": year.trunc(), "month": month.trunc(), "day": day.trunc(), "hour": 0, "minute": 0 }),
        zone,
    )
    .unwrap_or(f64::NAN)
}

/// `endOfLocalDay(start)`: the next local midnight, however many hours away.
fn end_of_local_day(start: f64) -> f64 {
    if !start.is_finite() {
        return f64::NAN;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a wall time in milliseconds"
    )]
    let later = (start + 36.0 * 60.0 * 60.0 * 1000.0) as i64;
    crate::core::supervisor::budgets::start_of_day(later)
}

/// `getDailyCost(db, { date })`: a day's spend, today's (by the store's clock) where none is named.
pub fn daily_cost(store: &Store, date: Option<String>) -> Outcome<Value> {
    #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
    let date = date.unwrap_or_else(|| crate::core::jobs::item::local_date_key(store.now() as f64));
    let start = start_of_day_for_key(&date);
    let end = end_of_local_day(start);
    on(store, |connection| {
        items::daily_cost(connection, &date, start, end)
    })
}

/// `runMemoryFacts(readGuards(db))`: whether a run is given a scope of its own here, and the
/// memory it is held to.
pub fn run_memory(store: &Store) -> Outcome<Value> {
    let guards = crate::core::store::guards::read_guards(store)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the guardrails' whole numbers"
    )]
    let memory = eo_process::run_scope::MemoryGuards {
        run_memory_max_mb: guards["runMemoryMaxMb"].as_f64().map(|mb| mb as u64),
        global_concurrency: guards["globalConcurrency"].as_f64().map_or(1, |n| n as i64),
    };
    let facts = eo_process::run_scope::run_memory_facts(
        memory,
        eo_process::run_scope::run_scopes().as_ref(),
        eo_process::run_scope::machine_memory_mb(),
    );
    Ok(json!({
        "applies": facts.applies,
        "reason": facts.reason,
        "totalMb": facts.total_mb,
        "defaultMb": facts.default_mb,
        "effectiveMb": facts.effective_mb,
    }))
}
