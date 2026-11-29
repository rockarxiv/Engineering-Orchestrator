//! The Rust port of `packages/core/src/trialPlan.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `mockedOutputBody` (`packages/core/src/trialPlan.ts:122`).
pub fn mocked_output_body(
    step_name: String,
    result_key: String,
    output: String,
) -> Result<String, String> {
    let _ = (&step_name, &result_key, &output);
    unimplemented!("port `mockedOutputBody` from packages/core/src/trialPlan.ts")
}

/// Port of `isMockedOutput` (`packages/core/src/trialPlan.ts:128`).
pub fn is_mocked_output(comment: serde_json::Value) -> Result<bool, String> {
    let _ = &comment;
    unimplemented!("port `isMockedOutput` from packages/core/src/trialPlan.ts")
}

/// Port of `trialStopChoiceOf` (`packages/core/src/trialPlan.ts:165`).
pub fn trial_stop_choice_of(reply: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &reply;
    unimplemented!("port `trialStopChoiceOf` from packages/core/src/trialPlan.ts")
}
