//! The Rust port of `packages/core/src/schemas/jobs.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `describeJobTrigger` (`packages/core/src/schemas/jobs.ts:492`).
pub fn describe_job_trigger(trigger: serde_json::Value) -> Result<String, String> {
    let _ = &trigger;
    unimplemented!("port `describeJobTrigger` from packages/core/src/schemas/jobs.ts")
}

/// Port of `describeItemOriginKind` (`packages/core/src/schemas/jobs.ts:521`).
pub fn describe_item_origin_kind(trigger: serde_json::Value) -> Result<String, String> {
    let _ = &trigger;
    unimplemented!("port `describeItemOriginKind` from packages/core/src/schemas/jobs.ts")
}

/// Port of `describeJobSchedule` (`packages/core/src/schemas/jobs.ts:532`).
pub fn describe_job_schedule(schedule: serde_json::Value) -> Result<String, String> {
    let _ = &schedule;
    unimplemented!("port `describeJobSchedule` from packages/core/src/schemas/jobs.ts")
}
