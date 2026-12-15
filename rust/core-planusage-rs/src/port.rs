//! The Rust port of `packages/core/src/planUsage.ts`.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt, lt, number_value};
use serde_json::{Value, json};

// recorded-literal: the constant PLAN_USAGE_WARNING_PERCENT from @eo/core
/// A window at or past this share is drawn amber.
const PLAN_USAGE_WARNING_PERCENT: f64 = 80.0;

/// Port of `planUsageRuntimeQualifies` (`packages/core/src/planUsage.ts:73`).
pub fn plan_usage_runtime_qualifies(runtime: Option<Value>) -> Result<bool, String> {
    let runtime = Js::opt(runtime.as_ref());
    if !runtime.truthy() {
        return Ok(false);
    }
    if runtime
        .get("enabled")?
        .strict_eq(&Js::owned(Value::Bool(false)))
    {
        return Ok(false);
    }
    let state = runtime.get("state")?;
    let state = if state.is_nullish() {
        let absent = runtime.get("source")?.is_str("absent");
        Js::owned(Value::from(if absent { "needs_consent" } else { "ready" }))
    } else {
        state
    };
    if state.is_str("needs_consent") || state.is_str("disabled") {
        return Ok(false);
    }
    Ok(runtime.get("auth")?.get("state")?.is_str("signed_in"))
}

/// `Math.max(a, b)` / `Math.min(a, b)`: NaN wins, and `+0` beats `-0` for max (`-0` for min).
fn math_extreme(a: f64, b: f64, max: bool) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() == max { a } else { b }
    } else if (a > b) == max {
        a
    } else {
        b
    }
}

/// Port of `shownPlanWindow` (`packages/core/src/planUsage.ts:100`).
pub fn shown_plan_window(reading: Value, now: f64) -> Result<Value, String> {
    let reading = Js::of(&reading);
    let resets_at = reading.get("resetsAt")?;
    // `now >= reading.resetsAt`: `now` is a number, so the comparison is numeric.
    if !resets_at.is_null() && now >= resets_at.to_number() {
        return Ok(json!({
            "window": reading.get("window")?.to_value(),
            "percent": 0, "tone": "neutral", "refused": false, "resetAt": null,
        }));
    }
    let utilization = reading.get("utilization")?;
    let refused = reading.get("status")?.is_str("rejected")
        || (!utilization.is_null() && utilization.to_number() >= 100.0);
    let percent = if utilization.is_null() {
        refused.then_some(100.0)
    } else {
        let at_least_zero = math_extreme(0.0, utilization.to_number(), true);
        Some(math_extreme(100.0, at_least_zero, false))
    };
    let tone = if refused {
        "danger"
    } else if percent.is_some_and(|p| p >= PLAN_USAGE_WARNING_PERCENT) {
        "warning"
    } else {
        "neutral"
    };
    Ok(json!({
        "window": reading.get("window")?.to_value(),
        "percent": percent.map_or(Value::Null, number_value),
        "tone": tone,
        "refused": refused,
        "resetAt": resets_at.to_value(),
    }))
}

/// A `Set`/`Map` marker's elements (a Map's as `[key, value]` pairs).
fn collection<'v>(value: &Js<'v>) -> Option<&'v [Value]> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let (tag, items) = o.iter().next()?;
    (tag == "$set" || tag == "$map").then_some(items.as_array()?.as_slice())
}

/// `for (const each of value)`: arrays, a `Set`'s elements, a `Map`'s pairs, a string's code
/// points.
fn iterate<'v>(value: &Js<'v>, name: &str) -> Result<Vec<Js<'v>>, String> {
    if let Some(items) = collection(value) {
        return Ok(items.iter().map(Js::of).collect());
    }
    match (value.input_json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(a.iter().map(Js::of).collect()),
        (_, Kind::String(u)) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                Js::owned(c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                ))
            })
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// Port of `nextPlanUsageChange` (`packages/core/src/planUsage.ts:116`).
pub fn next_plan_usage_change(backends: Value, now: f64) -> Result<Value, String> {
    let now = Js::owned(number_value(now));
    let mut next: Option<Value> = None;
    for backend in iterate(&Js::of(&backends), "backends")? {
        for reading in iterate(&backend.get("windows")?, "backend.windows")? {
            let resets_at = reading.get("resetsAt")?;
            if !resets_at.is_null()
                && gt(&resets_at, &now)
                && next.as_ref().is_none_or(|n| lt(&resets_at, &Js::of(n)))
            {
                next = Some(resets_at.to_value());
            }
        }
    }
    Ok(next.unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(utilization: Value, status: &str, resets_at: Value) -> Value {
        json!({ "window": "five_hour", "utilization": utilization, "status": status,
                "resetsAt": resets_at, "readAt": 0 })
    }

    #[test]
    fn shown_windows() {
        let w = shown_plan_window(reading(json!(85), "allowed", json!(100)), 50.0).unwrap();
        assert_eq!(w["tone"], "warning");
        assert_eq!(w["percent"], 85);
        let w = shown_plan_window(reading(json!(null), "rejected", json!(null)), 50.0).unwrap();
        assert_eq!(
            (w["percent"].clone(), w["tone"].clone()),
            (json!(100), json!("danger"))
        );
        let w = shown_plan_window(reading(json!(-0.0), "allowed", json!(10)), 50.0).unwrap();
        assert_eq!(
            (w["percent"].clone(), w["resetAt"].clone()),
            (json!(0), json!(null))
        );
        assert!(shown_plan_window(json!(null), 1.0).is_err());
    }

    #[test]
    fn next_change_reads_sets_and_strings() {
        let backends = json!({ "$set": [{ "windows": [{ "resetsAt": 30 }, { "resetsAt": 20 }] }] });
        assert_eq!(next_plan_usage_change(backends, 10.0).unwrap(), json!(20));
        let strings = json!([{ "windows": "ab" }]);
        assert_eq!(next_plan_usage_change(strings, 10.0).unwrap(), json!(null));
        assert!(next_plan_usage_change(json!([{}]), 1.0).is_err());
        assert!(next_plan_usage_change(json!(3), 1.0).is_err());
    }

    #[test]
    fn runtime_qualifies() {
        let ok = json!({ "source": "x", "auth": { "state": "signed_in" } });
        assert!(plan_usage_runtime_qualifies(Some(ok)).unwrap());
        let absent = json!({ "source": "absent", "auth": { "state": "signed_in" } });
        assert!(!plan_usage_runtime_qualifies(Some(absent)).unwrap());
        assert!(plan_usage_runtime_qualifies(Some(json!({}))).is_err());
    }
}
