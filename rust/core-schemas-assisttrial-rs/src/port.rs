//! The Rust port of `packages/core/src/schemas/assistTrial.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `trialPlanProblems` (`packages/core/src/schemas/assistTrial.ts:146`).
pub fn trial_plan_problems(
    draft: serde_json::Value,
    plan: serde_json::Value,
) -> Result<Vec<String>, String> {
    let _ = (&draft, &plan);
    unimplemented!("port `trialPlanProblems` from packages/core/src/schemas/assistTrial.ts")
}
