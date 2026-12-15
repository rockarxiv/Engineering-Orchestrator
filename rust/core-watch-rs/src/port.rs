//! The Rust port of `packages/core/src/watch.ts`: keep checking, the words and the shapes.
//!
//! The schemas stay in TypeScript; these are the functions the file exports, bar
//! `itemWatchLines`, which takes a function and stays in JS. `watchFindingsProblem` parses
//! each finding with `WatchFindingSchema`, so the one schema it needs is ported here as zod 4
//! (`zod@4.6.7`, English locale) runs it: the shape's keys in order, the first issue named.
//! The values are read with JS semantics (`eo_js`).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt, is_js_whitespace, number_to_string, number_value};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The most findings one intake check may report (EO-752).
const MAX_WATCH_FINDINGS: usize = 100;

/// The longest key a finding may have (EO-752).
const MAX_WATCH_FINDING_KEY_CHARS: usize = 200;

/// JS `Math.round`: halves toward positive infinity, `-0` for negatives that round to zero.
fn math_round(x: f64) -> f64 {
    if !x.is_finite() || x == x.trunc() {
        return x;
    }
    let floor = x.floor();
    let r = if x - floor >= 0.5 { floor + 1.0 } else { floor };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// `Math.round(value * 10) / 10`, printed.
fn tenths(value: f64) -> String {
    number_to_string(math_round(value * 10.0) / 10.0)
}

/// `watch.neverGivesUp === true`.
fn never_gives_up(watch: &Js<'_>) -> Result<bool, String> {
    Ok(watch
        .get("neverGivesUp")?
        .strict_eq(&Js::owned(Value::Bool(true))))
}

/// Port of `watchNeverGivesUp` (`packages/core/src/watch.ts:67`).
pub fn watch_never_gives_up(watch: Value) -> Result<bool, String> {
    never_gives_up(&Js::of(&watch))
}

/// `{ ...value }`: own enumerable properties, an array's and a string's by index.
/// (Copied from `rust/templatemerge-rs`.)
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| {
                let s = String::from_utf16(&[*unit])
                    .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
                (i.to_string(), s)
            })
            .collect(),
        _ => Map::new(),
    }
}

/// Port of `settledWatch` (`packages/core/src/watch.ts:77`).
pub fn settled_watch(watch: Value) -> Result<Value, String> {
    let watch = Js::of(&watch);
    if watch.is_nullish() {
        return Err(format!(
            "TypeError: Cannot destructure property 'neverGivesUp' of 'watch' as it is {}.",
            if watch.is_null() { "null" } else { "undefined" }
        ));
    }
    let never = watch.get("neverGivesUp")?.to_value();
    let mut rest = spread(&watch);
    rest.shift_remove("neverGivesUp");
    if Js::of(&never).strict_eq(&Js::owned(Value::Bool(true))) {
        rest.insert("neverGivesUp".into(), never);
    }
    Ok(Value::Object(rest))
}

/// zod's name for what it received (`util.parsedType`, then the locale's `getTypeName`).
fn received(v: &Js<'_>) -> String {
    match v.kind() {
        Kind::Undefined => "undefined".into(),
        Kind::Null => "null".into(),
        Kind::Bool(_) => "boolean".into(),
        Kind::Number(n) if n.is_nan() => "NaN".into(),
        Kind::Number(n) if n.is_infinite() => number_to_string(n),
        Kind::Number(_) => "number".into(),
        Kind::String(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(_) => "object".into(),
    }
}

fn invalid_type(expected: &str, v: &Js<'_>) -> String {
    format!(
        "Invalid input: expected {expected}, received {}",
        received(v)
    )
}

/// What one field of `WatchFindingSchema` is.
enum Field {
    /// `z.string()`, with `.trim().min(1)` when `trimmed`, and a `.max(n)`.
    Str { trimmed: bool, max: Option<usize> },
    /// `z.record(z.string(), z.unknown())`, which any plain object passes.
    Record,
}

/// `WatchFindingSchema`'s shape, in order: name, optional, kind.
const SHAPE: [(&str, bool, Field); 6] = [
    (
        "key",
        false,
        Field::Str {
            trimmed: true,
            max: Some(MAX_WATCH_FINDING_KEY_CHARS),
        },
    ),
    (
        "title",
        false,
        Field::Str {
            trimmed: true,
            max: None,
        },
    ),
    (
        "body",
        true,
        Field::Str {
            trimmed: false,
            max: None,
        },
    ),
    ("spec", true, Field::Record),
    (
        "existingBranch",
        true,
        Field::Str {
            trimmed: true,
            max: None,
        },
    ),
    (
        "repository",
        true,
        Field::Str {
            trimmed: true,
            max: None,
        },
    ),
];

fn trim_units(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// One field's first issue, or the value it parses to (a string's units).
fn parse_field(v: &Js<'_>, optional: bool, field: &Field) -> Result<Option<Vec<u16>>, String> {
    if optional && v.is_undefined() {
        return Ok(None);
    }
    match (field, v.kind()) {
        (Field::Record, Kind::Object(_)) => Ok(None),
        (Field::Record, _) => Err(invalid_type("record", v)),
        (Field::Str { trimmed, max }, Kind::String(units)) => {
            let units = if *trimmed {
                trim_units(&units).to_vec()
            } else {
                units
            };
            if *trimmed && units.is_empty() {
                return Err("Too small: expected string to have >=1 characters".into());
            }
            if let Some(max) = max.filter(|max| units.len() > *max) {
                return Err(format!(
                    "Too big: expected string to have <={max} characters"
                ));
            }
            Ok(Some(units))
        }
        (Field::Str { .. }, _) => Err(invalid_type("string", v)),
    }
}

/// `WatchFindingSchema.safeParse(entry)`: the parsed key, or the first issue's path and
/// message.
fn parse_finding(entry: &Js<'_>) -> Result<Vec<u16>, (Vec<&'static str>, String)> {
    if !matches!(entry.kind(), Kind::Object(_)) {
        return Err((vec![], invalid_type("object", entry)));
    }
    let mut key = Vec::new();
    for (name, optional, field) in &SHAPE {
        // INFALLIBLE: a property read on an object never throws.
        let value = entry.get(name).unwrap_or(Js::UNDEFINED);
        match parse_field(&value, *optional, field) {
            Err(message) => return Err((vec![*name], message)),
            Ok(Some(units)) if *name == "key" => key = units,
            Ok(_) => {}
        }
    }
    Ok(key)
}

/// Port of `watchFindingsProblem` (`packages/core/src/watch.ts:147`).
pub fn watch_findings_problem(findings: Value) -> Result<Value, String> {
    let findings = Js::of(&findings);
    let length = findings.get("length")?;
    if gt(&length, &Js::owned(Value::from(MAX_WATCH_FINDINGS))) {
        return Ok(Value::String(format!(
            "An intake check may report at most {MAX_WATCH_FINDINGS} findings, and this one reported {}.",
            length.to_js_string()
        )));
    }
    let Kind::Array(entries) = findings.kind() else {
        return Err(
            "TypeError: findings.entries is not a function or its return value is not iterable"
                .into(),
        );
    };
    let mut seen: HashMap<Vec<u16>, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let key = match parse_finding(&Js::of(entry)) {
            Ok(key) => key,
            Err((path, message)) => {
                let path = if path.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", path.join("."))
                };
                return Ok(Value::String(format!(
                    "findings[{index}] is not a finding EO can file{path}: {message}."
                )));
            }
        };
        if let Some(before) = seen.get(&key) {
            return Ok(Value::String(format!(
                "findings[{before}] and findings[{index}] both have the key \"{}\". Each finding needs a key of its own.",
                String::from_utf16_lossy(&key)
            )));
        }
        seen.insert(key, index);
    }
    Ok(Value::Null)
}

/// `count(value, one, many)`: "1 minute", "5 minutes", "1.5 hours".
fn count(value: f64, one: &str, many: &str) -> String {
    let rounded = math_round(value * 10.0) / 10.0;
    format!(
        "{} {}",
        number_to_string(rounded),
        if rounded == 1.0 { one } else { many }
    )
}

/// `Math.max(ms, 0)`: NaN wins, and `+0` beats `-0`.
fn duration_words(ms: f64) -> String {
    let minutes = if ms.is_nan() { ms } else { ms.max(0.0) + 0.0 } / 60_000.0;
    if minutes < 60.0 {
        return count(math_round(minutes), "minute", "minutes");
    }
    let hours = minutes / 60.0;
    if hours < 48.0 {
        return count(hours, "hour", "hours");
    }
    count(hours / 24.0, "day", "days")
}

/// Port of `watchDurationWords` (`packages/core/src/watch.ts:207`).
pub fn watch_duration_words(ms: f64) -> Result<String, String> {
    Ok(duration_words(ms))
}

/// `watchIntervalWords` on whatever `everyMinutes` holds: compared and divided as numbers,
/// but the last `value === 1` is strict.
fn interval_words(every_minutes: &Js<'_>) -> String {
    let every = |value: &Js<'_>, one: &str, many: &str| {
        if value.strict_eq(&Js::owned(Value::from(1))) {
            one.to_owned()
        } else {
            format!("{} {many}", tenths(value.to_number()))
        }
    };
    let n = every_minutes.to_number();
    if n >= 1440.0 && n % 1440.0 == 0.0 {
        return every(&Js::owned(number_value(n / 1440.0)), "day", "days");
    }
    if n >= 60.0 && n % 60.0 == 0.0 {
        return every(&Js::owned(number_value(n / 60.0)), "hour", "hours");
    }
    every(every_minutes, "minute", "minutes")
}

/// Port of `watchIntervalWords` (`packages/core/src/watch.ts:234`).
pub fn watch_interval_words(every_minutes: f64) -> Result<String, String> {
    Ok(interval_words(&Js::owned(number_value(every_minutes))))
}

fn give_up_words(watch: &Js<'_>) -> Result<String, String> {
    if never_gives_up(watch)? {
        return Ok("never gives up".into());
    }
    let hours = watch.get("giveUpAfterHours")?.to_number();
    Ok(format!(
        "gives up after {}",
        duration_words(hours * 3_600_000.0)
    ))
}

/// Port of `watchGiveUpWords` (`packages/core/src/watch.ts:242`).
pub fn watch_give_up_words(watch: Value) -> Result<String, String> {
    give_up_words(&Js::of(&watch))
}

/// Port of `watchLine` (`packages/core/src/watch.ts:220`).
pub fn watch_line(step: Value) -> Result<Value, String> {
    let step = Js::of(&step);
    let watch = step.get("watch")?;
    if watch.is_nullish() {
        return Ok(Value::Null);
    }
    Ok(Value::String(format!(
        "Checks every {} · {}",
        interval_words(&watch.get("everyMinutes")?),
        give_up_words(&watch)?
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_read_naturally() {
        assert_eq!(watch_duration_words(30.0 * 60_000.0).unwrap(), "30 minutes");
        assert_eq!(
            watch_duration_words(36.0 * 3_600_000.0).unwrap(),
            "36 hours"
        );
        assert_eq!(watch_duration_words(168.5 * 3_600_000.0).unwrap(), "7 days");
        assert_eq!(watch_interval_words(1440.0).unwrap(), "day");
        assert_eq!(watch_interval_words(90.0).unwrap(), "90 minutes");
        assert_eq!(watch_interval_words(360.0).unwrap(), "6 hours");
        let step = json!({ "watch": { "everyMinutes": "1", "giveUpAfterHours": 1, "neverGivesUp": true } });
        assert_eq!(
            watch_line(step).unwrap(),
            json!("Checks every 1 minutes · never gives up")
        );
        assert_eq!(math_round(-2.5), -2.0);
    }

    #[test]
    fn settled_keeps_only_a_true_flag() {
        let out = settled_watch(json!({ "neverGivesUp": false, "everyMinutes": 5 })).unwrap();
        assert_eq!(out, json!({ "everyMinutes": 5 }));
        let out = settled_watch(json!({ "neverGivesUp": true, "everyMinutes": 5 })).unwrap();
        assert_eq!(out, json!({ "everyMinutes": 5, "neverGivesUp": true }));
        assert!(settled_watch(Value::Null).is_err());
    }

    #[test]
    fn findings_name_the_first_problem() {
        let dup = json!([{ "key": " a ", "title": "t" }, { "key": "a", "title": "u" }]);
        assert_eq!(
            watch_findings_problem(dup).unwrap(),
            json!(
                "findings[0] and findings[1] both have the key \"a\". Each finding needs a key of its own."
            )
        );
        let blank = json!([{ "key": "k", "title": "  " }]);
        assert_eq!(
            watch_findings_problem(blank).unwrap(),
            json!(
                "findings[0] is not a finding EO can file (title): Too small: expected string to have >=1 characters."
            )
        );
        let spec = json!([{ "key": "k", "title": "t", "spec": [] }]);
        assert_eq!(
            watch_findings_problem(spec).unwrap(),
            json!(
                "findings[0] is not a finding EO can file (spec): Invalid input: expected record, received array."
            )
        );
        assert!(watch_findings_problem(json!(3)).is_err());
        assert!(watch_findings_problem(Value::Null).is_err());
    }
}
