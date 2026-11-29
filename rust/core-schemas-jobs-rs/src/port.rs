//! The Rust port of `packages/core/src/schemas/jobs.ts`: a job's trigger and schedule as one
//! line of prose (EO-304, EO-306).
//!
//! The schemas stay in TypeScript; these are the functions the file exports. Values are read
//! with JS semantics (`eo_js`): template literals print with `ToString`, and
//! `WEEKDAY_NAMES[weekday]` is a property read on an array, keyed by the weekday's string.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::Value;

// recorded-literal: the constant WEEKDAY_NAMES from @eo/core
const WEEKDAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Port of `describeJobTrigger` (`packages/core/src/schemas/jobs.ts:492`).
pub fn describe_job_trigger(trigger: Value) -> Result<String, String> {
    let trigger = Js::of(&trigger);
    let kind = trigger.get("kind")?;
    if kind.is_str("manual") {
        return Ok("When you run it".into());
    }
    if kind.is_str("from-discussion") {
        return Ok("When you press Create in its conversation".into());
    }
    if kind.is_str("webhook") {
        return Ok("When an event arrives at its webhook".into());
    }
    if kind.is_str("watch") {
        let every = trigger.get("everyMinutes")?;
        let words = if every.strict_eq(&Js::owned(Value::from(1))) {
            "minute".to_owned()
        } else {
            format!("{} minutes", every.to_js_string())
        };
        return Ok(format!(
            "When its module finds something, checking every {words}"
        ));
    }
    schedule_words(&trigger.get("schedule")?)
}

/// Port of `describeItemOriginKind` (`packages/core/src/schemas/jobs.ts:521`).
pub fn describe_item_origin_kind(trigger: Value) -> Result<String, String> {
    let trigger = Js::of(&trigger);
    Ok(if trigger.is_str("from-discussion") {
        "conversation"
    } else if trigger.is_str("webhook") {
        "webhook"
    } else if trigger.is_str("watch") {
        "watch"
    } else {
        "job"
    }
    .into())
}

/// `WEEKDAY_NAMES[weekday] ?? "Sunday"`: an index finds a name, `length` the count, and
/// `__proto__` `Array.prototype`, which prints as an empty array does.
fn weekday_name(weekday: &Js<'_>) -> String {
    let key = weekday.to_js_string();
    match key.as_str() {
        "length" => return WEEKDAY_NAMES.len().to_string(),
        "__proto__" => return String::new(),
        _ => {}
    }
    let index = key
        .parse::<usize>()
        .ok()
        .filter(|i| i.to_string() == key)
        .and_then(|i| WEEKDAY_NAMES.get(i));
    index.copied().unwrap_or("Sunday").to_owned()
}

/// `String(n).padStart(2, "0")`.
fn two_digits(value: &Js<'_>) -> String {
    let text = value.to_js_string();
    let short = 2usize.saturating_sub(text.encode_utf16().count());
    format!("{}{text}", "0".repeat(short))
}

fn clock_of(schedule: &Js<'_>) -> Result<String, String> {
    Ok(format!(
        "{}:{}",
        two_digits(&schedule.get("hour")?),
        two_digits(&schedule.get("minute")?)
    ))
}

fn schedule_words(schedule: &Js<'_>) -> Result<String, String> {
    let kind = schedule.get("kind")?;
    if kind.is_str("daily") {
        return Ok(format!("Daily at {}", clock_of(schedule)?));
    }
    if kind.is_str("weekly") {
        let day = weekday_name(&schedule.get("weekday")?);
        return Ok(format!("{day}s at {}", clock_of(schedule)?));
    }
    Ok(format!(
        "Whenever \"{}\" comes round",
        schedule.get("expression")?.to_js_string()
    ))
}

/// Port of `describeJobSchedule` (`packages/core/src/schemas/jobs.ts:532`).
pub fn describe_job_schedule(schedule: Value) -> Result<String, String> {
    schedule_words(&Js::of(&schedule))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn triggers_in_words() {
        assert_eq!(
            describe_job_trigger(json!({ "kind": "watch", "everyMinutes": 1 })).unwrap(),
            "When its module finds something, checking every minute"
        );
        assert_eq!(
            describe_job_trigger(json!({ "kind": "watch", "everyMinutes": 15 })).unwrap(),
            "When its module finds something, checking every 15 minutes"
        );
        let schedule =
            json!({ "kind": "schedule", "schedule": { "kind": "daily", "hour": 8, "minute": 5 } });
        assert_eq!(describe_job_trigger(schedule).unwrap(), "Daily at 08:05");
        assert!(describe_job_trigger(json!({ "kind": "schedule" })).is_err());
        assert_eq!(describe_item_origin_kind(json!("watch")).unwrap(), "watch");
    }

    #[test]
    fn weekdays_are_array_reads() {
        let weekly = |weekday: Value| {
            describe_job_schedule(
                json!({ "kind": "weekly", "weekday": weekday, "hour": 7, "minute": 30 }),
            )
            .unwrap()
        };
        assert_eq!(weekly(json!(6)), "Saturdays at 07:30");
        assert_eq!(weekly(json!("2")), "Tuesdays at 07:30");
        assert_eq!(weekly(json!(9)), "Sundays at 07:30");
        assert_eq!(weekly(json!("01")), "Sundays at 07:30");
        assert_eq!(weekly(json!("length")), "7s at 07:30");
        assert_eq!(
            describe_job_schedule(json!({ "kind": "daily", "hour": 123, "minute": "" })).unwrap(),
            "Daily at 123:00"
        );
    }
}
