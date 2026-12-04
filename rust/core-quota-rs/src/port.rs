//! The Rust port of `packages/core/src/quota.ts`: a run stopped because the backend's plan
//! window filled up, and what a person is told about it.
//!
//! `createQuotaRefusals` returns closures and stays in TypeScript. `new Date(at).toISOString()`
//! is written out here (`iso_string`): V8's time clip, its proleptic Gregorian calendar and its
//! six-digit years outside 0000..9999, and the `RangeError` for an instant past ±8.64e15 ms.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, number_value, string_to_number};
use serde_json::Value;

const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;
const DAY: f64 = 24.0 * HOUR;
/// How far behind now a reset may sit and still be believed.
const RESET_BEHIND_MS: f64 = 5.0 * MINUTE;
/// How far ahead of now a reset may sit and still be believed.
const RESET_AHEAD_MS: f64 = 31.0 * DAY;

/// Port of `isQuotaRefusal` (`packages/core/src/quota.ts:17`).
pub fn is_quota_refusal(event: Value) -> Result<bool, String> {
    Ok(Js::of(&event).get("status")?.is_str("rejected"))
}

fn unnamed(window: &str) -> bool {
    let named = window.trim_matches(is_js_whitespace);
    named.is_empty() || named == "unknown"
}

/// Port of `isUnnamedWindow` (`packages/core/src/quota.ts:76`).
pub fn is_unnamed_window(window: String) -> Result<bool, String> {
    Ok(unnamed(&window))
}

/// `now` as `quotaResetAt` reads it: `now - RESET_BEHIND_MS` and `now + RESET_AHEAD_MS`, the
/// second a string concatenation when `now` is a string or an object.
fn window_around(now: &Js<'_>) -> (f64, f64) {
    let behind = now.to_number() - RESET_BEHIND_MS;
    let ahead = match now.kind() {
        Kind::String(_) | Kind::Array(_) | Kind::Object(_) => string_to_number(&format!(
            "{}{}",
            now.to_js_string(),
            number_to_string(RESET_AHEAD_MS)
        )),
        _ => now.to_number() + RESET_AHEAD_MS,
    };
    (behind, ahead)
}

/// `quotaResetAt(resetsAt, now)` over JS values: `Number.isFinite` does not coerce.
fn reset_at(resets_at: &Js<'_>, now: &Js<'_>) -> Option<f64> {
    let Kind::Number(resets_at) = resets_at.kind() else {
        return None;
    };
    if !resets_at.is_finite() {
        return None;
    }
    let (behind, ahead) = window_around(now);
    let believable = |at: f64| at >= behind && at <= ahead;
    if believable(resets_at * 1000.0) {
        return Some(resets_at * 1000.0);
    }
    believable(resets_at).then_some(resets_at)
}

fn number_js(n: f64) -> Js<'static> {
    Js::owned(number_value(n))
}

fn optional_js(n: Option<f64>) -> Js<'static> {
    n.map_or(Js::UNDEFINED, number_js)
}

/// Port of `quotaResetAt` (`packages/core/src/quota.ts:164`).
pub fn quota_reset_at(resets_at: Option<f64>, now: f64) -> Result<Value, String> {
    Ok(reset_at(&optional_js(resets_at), &number_js(now)).map_or(Value::Null, number_value))
}

/// JS `Math.round`: halves toward positive infinity.
fn math_round(x: f64) -> f64 {
    if !x.is_finite() || x == x.trunc() {
        return x;
    }
    let floor = x.floor();
    let r = if x - floor >= 0.5 { floor + 1.0 } else { floor };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// Port of `magnitude` (`packages/core/src/quota.ts:185`).
fn magnitude(ms: f64) -> String {
    if ms < MINUTE {
        return "under a minute".into();
    }
    let (count, unit) = if ms < 90.0 * MINUTE {
        (math_round(ms / MINUTE), "minute")
    } else if ms < 48.0 * HOUR {
        (math_round(ms / HOUR), "hour")
    } else {
        (math_round(ms / DAY), "day")
    };
    let plural = if count == 1.0 { "" } else { "s" };
    format!("about {} {unit}{plural}", number_to_string(count))
}

/// `new Date(at).toISOString()`.
fn iso_string(at: f64) -> Result<String, String> {
    if !at.is_finite() || at.abs() > 8.64e15 {
        return Err("RangeError: Invalid time value".into());
    }
    #[expect(clippy::cast_possible_truncation, reason = "time-clipped to ±8.64e15")]
    let t = at.trunc() as i64;
    let days = t.div_euclid(86_400_000);
    let ms = t.rem_euclid(86_400_000);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{}{:06}", if year < 0 { '-' } else { '+' }, year.abs())
    };
    Ok(format!(
        "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    ))
}

/// Port of `utcStamp` (`packages/core/src/quota.ts:209`). The ISO string is ASCII.
fn utc_stamp(at: f64) -> Result<String, String> {
    let iso = iso_string(at)?;
    Ok(format!("{} {} UTC", &iso[..10], &iso[11..16]))
}

fn describe(resets_at: &Js<'_>, now: &Js<'_>) -> Result<String, String> {
    let Some(at) = reset_at(resets_at, now) else {
        return Ok("The backend did not say when the window refreshes, and EO is not going to invent a time for it.".into());
    };
    let now = now.to_number();
    if at <= now {
        return Ok(format!(
            "The window refreshed {} ago — {}.",
            magnitude(now - at),
            utc_stamp(at)?
        ));
    }
    Ok(format!(
        "The window refreshes in {} — {}.",
        magnitude(at - now),
        utc_stamp(at)?
    ))
}

/// Port of `describeQuotaReset` (`packages/core/src/quota.ts:225`).
pub fn describe_quota_reset(resets_at: Option<f64>, now: f64) -> Result<String, String> {
    describe(&optional_js(resets_at), &number_js(now))
}

/// Port of `carryOnWhen` (`packages/core/src/quota.ts:247`), with `alreadyRefreshed`.
fn carry_on_when(event: &Js<'_>, now: &Js<'_>) -> Result<String, String> {
    let at = reset_at(&event.get("resetsAt")?, now);
    if at.is_some_and(|at| at <= now.to_number()) {
        return Ok("EO picks the work back up".into());
    }
    let provider = event.get("provider")?.to_js_string();
    if reset_at(&event.get("resetsAt")?, now).is_none() {
        return Ok(format!(
            "EO holds the work on \"{provider}\" until somebody says the window is back (Carry on now, on EO's message about the limit)"
        ));
    }
    Ok(format!("EO holds the work on \"{provider}\" until then"))
}

fn window_phrase(window: &str) -> String {
    if unnamed(window) {
        return "a usage window it did not name".into();
    }
    let named = window.trim_matches(is_js_whitespace);
    format!("its {} usage window", named.replace('_', "-"))
}

/// Port of `quotaWindowPhrase` (`packages/core/src/quota.ts:260`).
pub fn quota_window_phrase(window: String) -> Result<String, String> {
    Ok(window_phrase(&window))
}

/// Port of `quotaStopReason` (`packages/core/src/quota.ts:288`).
pub fn quota_stop_reason(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let agent_name = input.destructure("agentName")?;
    let event = input.destructure("event")?;
    let now = input.destructure("now")?;
    let provider = event.get("provider")?.to_js_string();
    let window = event.get("window")?;
    let window = match window.kind() {
        Kind::String(_) => window.as_string().unwrap_or_default(),
        Kind::Undefined | Kind::Null => return window.get("trim").map(|_| String::new()),
        _ => return Err("TypeError: window.trim is not a function".into()),
    };
    let agent_name = agent_name.to_js_string();
    let first = format!(
        "The \"{provider}\" backend refused this run: {} is full. The run stopped there, and nothing has been retried.",
        window_phrase(&window)
    );
    let second = format!(
        "Retrying could not help. A limit does not clear in the seconds between attempts, so asking again would spend an allowance that is already gone, fail the same way, and bury this reason one message deeper. If {agent_name} looks as though it produced something malformed just before this, that is the same turn being cut off mid-sentence — not a schema anybody needs to change."
    );
    let third = format!(
        "{} {}, and {agent_name} carries on by itself in the same conversation from where this run stopped. Nobody needs to reply here.",
        describe(&event.get("resetsAt")?, &now)?,
        carry_on_when(&event, &now)?
    );
    Ok([first, second, third].join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn iso_strings_follow_v8() {
        assert_eq!(iso_string(0.0).unwrap(), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_string(-2500.0).unwrap(), "1969-12-31T23:59:57.500Z");
        assert_eq!(iso_string(-0.5).unwrap(), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_string(8.64e15).unwrap(), "+275760-09-13T00:00:00.000Z");
        assert_eq!(iso_string(-8.64e15).unwrap(), "-271821-04-20T00:00:00.000Z");
        assert_eq!(
            iso_string(-62_198_755_200_000.0).unwrap(),
            "-000001-01-01T00:00:00.000Z"
        );
        assert_eq!(
            iso_string(951_782_400_000.0).unwrap(),
            "2000-02-29T00:00:00.000Z"
        );
        assert!(iso_string(8.64e15 + 1.0).is_err());
        assert!(iso_string(f64::NAN).is_err());
    }

    #[test]
    fn reset_readings() {
        assert_eq!(quota_reset_at(Some(3.0), 42.0).unwrap(), json!(3000));
        assert_eq!(
            quota_reset_at(Some(1_788_381_600.0), 1_787_949_600_000.0).unwrap(),
            json!(1_788_381_600_000_i64)
        );
        assert_eq!(quota_reset_at(None, 1.0).unwrap(), Value::Null);
        assert_eq!(quota_reset_at(Some(f64::NAN), 1.0).unwrap(), Value::Null);
        assert_eq!(
            quota_reset_at(Some(-0.0), 0.5).unwrap(),
            json!({ "$num": "-0" })
        );
        assert_eq!(magnitude(89.0 * MINUTE), "about 89 minutes");
        assert_eq!(magnitude(HOUR * 1.4 + 30.0 * MINUTE), "about 2 hours");
        assert_eq!(magnitude(DAY * 2.6), "about 3 days");
        assert_eq!(magnitude(MINUTE), "about 1 minute");
        assert_eq!(
            describe_quota_reset(Some(100.0), 3.0).unwrap(),
            "The window refreshes in about 2 minutes — 1970-01-01 00:01 UTC."
        );
        assert!(describe_quota_reset(Some(1e300), 1e303).is_err());
    }

    #[test]
    fn stop_reasons() {
        let reason = quota_stop_reason(json!({
            "agentName": "Imp", "now": 0,
            "event": { "provider": "claude", "window": " five_hour ", "status": "rejected" },
        }))
        .unwrap();
        assert!(reason.starts_with(
            "The \"claude\" backend refused this run: its five-hour usage window is full."
        ));
        assert!(reason.contains("until somebody says the window is back"));
        assert!(quota_stop_reason(json!({ "event": { "window": 3 } })).is_err());
        assert!(quota_stop_reason(json!({ "event": {} })).is_err());
        assert_eq!(window_around(&Js::owned(json!("5"))).1, 52_678_400_000.0);
        assert!(is_quota_refusal(json!({ "status": "rejected" })).unwrap());
        assert!(is_unnamed_window(" unknown ".into()).unwrap());
    }
}
