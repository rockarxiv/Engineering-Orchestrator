//! The Rust port of `packages/core/src/planUsage.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `planUsageRuntimeQualifies` (`packages/core/src/planUsage.ts:71`).
pub fn plan_usage_runtime_qualifies(runtime: Option<serde_json::Value>) -> Result<bool, String> {
    let _ = &runtime;
    unimplemented!("port `planUsageRuntimeQualifies` from packages/core/src/planUsage.ts")
}

/// Port of `shownPlanWindow` (`packages/core/src/planUsage.ts:99`).
pub fn shown_plan_window(
    reading: serde_json::Value,
    now: f64,
) -> Result<serde_json::Value, String> {
    let _ = (&reading, &now);
    unimplemented!("port `shownPlanWindow` from packages/core/src/planUsage.ts")
}

/// Port of `nextPlanUsageChange` (`packages/core/src/planUsage.ts:114`).
pub fn next_plan_usage_change(
    backends: Vec<serde_json::Value>,
    now: f64,
) -> Result<Option<f64>, String> {
    let _ = (&backends, &now);
    unimplemented!("port `nextPlanUsageChange` from packages/core/src/planUsage.ts")
}
