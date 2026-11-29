//! The Rust port of `apps/desktop/src/main/schedule/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `parseCronExpression` (`apps/desktop/src/main/schedule/cron.ts:56`).
pub fn parse_cron_expression(expression: String) -> Result<serde_json::Value, String> {
    let _ = &expression;
    unimplemented!("port `parseCronExpression` from apps/desktop/src/main/schedule/cron.ts")
}

/// Port of `compileSchedule` (`apps/desktop/src/main/schedule/cron.ts:148`).
pub fn compile_schedule(schedule: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &schedule;
    unimplemented!("port `compileSchedule` from apps/desktop/src/main/schedule/cron.ts")
}

/// Port of `nextOccurrenceAfter` (`apps/desktop/src/main/schedule/cron.ts:186`).
pub fn next_occurrence_after(
    fields: serde_json::Value,
    after: f64,
    time_zone: String,
) -> Result<Option<f64>, String> {
    let _ = (&fields, &after, &time_zone);
    unimplemented!("port `nextOccurrenceAfter` from apps/desktop/src/main/schedule/cron.ts")
}

/// Port of `isKnownTimeZone` (`apps/desktop/src/main/schedule/timeZone.ts:57`).
pub fn is_known_time_zone(time_zone: String) -> Result<bool, String> {
    let _ = &time_zone;
    unimplemented!("port `isKnownTimeZone` from apps/desktop/src/main/schedule/timeZone.ts")
}

/// Port of `zonedPartsOf` (`apps/desktop/src/main/schedule/timeZone.ts:67`).
pub fn zoned_parts_of(instant: f64, time_zone: String) -> Result<serde_json::Value, String> {
    let _ = (&instant, &time_zone);
    unimplemented!("port `zonedPartsOf` from apps/desktop/src/main/schedule/timeZone.ts")
}

/// Port of `offsetAt` (`apps/desktop/src/main/schedule/timeZone.ts:77`).
pub fn offset_at(instant: f64, time_zone: String) -> Result<f64, String> {
    let _ = (&instant, &time_zone);
    unimplemented!("port `offsetAt` from apps/desktop/src/main/schedule/timeZone.ts")
}

/// Port of `instantOfZoned` (`apps/desktop/src/main/schedule/timeZone.ts:101`).
pub fn instant_of_zoned(parts: serde_json::Value, time_zone: String) -> Result<f64, String> {
    let _ = (&parts, &time_zone);
    unimplemented!("port `instantOfZoned` from apps/desktop/src/main/schedule/timeZone.ts")
}

/// Port of `formatZonedClock` (`apps/desktop/src/main/schedule/timeZone.ts:108`).
pub fn format_zoned_clock(instant: f64, time_zone: String) -> Result<String, String> {
    let _ = (&instant, &time_zone);
    unimplemented!("port `formatZonedClock` from apps/desktop/src/main/schedule/timeZone.ts")
}
