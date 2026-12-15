//! The Rust port of `packages/core/src/limits.ts`: how long a step's work may take, and the
//! one sentence for a step limit the run timeout cannot honour.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, number_to_string, number_value};
use serde_json::Value;

/// How long a module step may run when nobody has set a limit: ten minutes.
pub const DEFAULT_MODULE_TIMEOUT_MS: f64 = 10.0 * 60.0 * 1000.0;

/// Port of `stepTimeoutMs` (`packages/core/src/limits.ts:26`).
pub fn step_timeout_ms(step: Option<Value>) -> Result<Value, String> {
    let step = Js::opt(step.as_ref());
    // `step?.timeoutMs ?? DEFAULT_MODULE_TIMEOUT_MS`
    let timeout = if step.is_nullish() {
        Js::UNDEFINED
    } else {
        step.get("timeoutMs")?
    };
    Ok(if timeout.is_nullish() {
        number_value(DEFAULT_MODULE_TIMEOUT_MS)
    } else {
        timeout.to_value()
    })
}

/// `n === 1 ? "" : "s"`.
fn plural(n: f64) -> &'static str {
    if n == 1.0 { "" } else { "s" }
}

/// `describeDuration` over any value, as `timeLimitBoundProblem` passes its input's fields.
fn describe(ms: &Js<'_>) -> String {
    let n = ms.to_number();
    if n % 60_000.0 == 0.0 {
        let minutes = n / 60_000.0;
        return format!("{} minute{}", number_to_string(minutes), plural(minutes));
    }
    if n % 1000.0 == 0.0 {
        let seconds = n / 1000.0;
        return format!("{} second{}", number_to_string(seconds), plural(seconds));
    }
    format!("{}ms", ms.to_js_string())
}

/// Port of `describeDuration` (`packages/core/src/limits.ts:39`).
pub fn describe_duration(ms: f64) -> Result<String, String> {
    Ok(describe(&Js::owned(number_value(ms))))
}

/// JS `a <= b`: two strings (objects and arrays become theirs) compare by UTF-16 code
/// units, anything else as numbers, and NaN compares false.
fn le(a: &Js<'_>, b: &Js<'_>) -> bool {
    let prim_str = |v: &Js<'_>| match v.kind() {
        Kind::String(u) => Some(u),
        Kind::Array(_) | Kind::Object(_) => Some(v.to_js_string().encode_utf16().collect()),
        _ => None,
    };
    match (prim_str(a), prim_str(b)) {
        (Some(x), Some(y)) => x <= y,
        _ => a.to_number() <= b.to_number(),
    }
}

/// Port of `timeLimitBoundProblem` (`packages/core/src/limits.ts:80`).
pub fn time_limit_bound_problem(input: Value) -> Result<Option<String>, String> {
    let input = Js::of(&input);
    if le(&input.get("timeoutMs")?, &input.get("runTimeoutMs")?) {
        return Ok(None);
    }
    Ok(Some(format!(
        "\"{}\" may run for {}, which is longer than the run timeout of {}. Raise the run timeout under Settings → Guardrails, or lower this step's limit.",
        input.get("stepName")?.to_js_string(),
        describe(&input.get("timeoutMs")?),
        describe(&input.get("runTimeoutMs")?),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn durations_in_the_unit_typed() {
        assert_eq!(describe_duration(60_000.0).unwrap(), "1 minute");
        assert_eq!(describe_duration(90_000.0).unwrap(), "90 seconds");
        assert_eq!(describe_duration(1000.0).unwrap(), "1 second");
        assert_eq!(describe_duration(0.5).unwrap(), "0.5ms");
        assert_eq!(describe_duration(-0.0).unwrap(), "0 minutes");
        assert_eq!(describe_duration(f64::NAN).unwrap(), "NaNms");
    }

    #[test]
    fn default_applies_only_when_nullish() {
        assert_eq!(step_timeout_ms(None).unwrap(), json!(600_000));
        assert_eq!(
            step_timeout_ms(Some(json!({ "timeoutMs": 0 }))).unwrap(),
            json!(0)
        );
        assert_eq!(step_timeout_ms(Some(json!("x"))).unwrap(), json!(600_000));
    }

    #[test]
    fn bound_problem_only_when_longer() {
        let ok = json!({ "stepName": "M", "timeoutMs": 10, "runTimeoutMs": 10 });
        assert_eq!(time_limit_bound_problem(ok).unwrap(), None);
        let bad = json!({ "stepName": "M", "timeoutMs": 2_400_000, "runTimeoutMs": 1_800_000 });
        assert!(
            time_limit_bound_problem(bad)
                .unwrap()
                .unwrap()
                .starts_with("\"M\" may run for 40 minutes")
        );
        assert!(time_limit_bound_problem(json!({})).unwrap().is_some());
        assert!(time_limit_bound_problem(Value::Null).is_err());
    }
}
