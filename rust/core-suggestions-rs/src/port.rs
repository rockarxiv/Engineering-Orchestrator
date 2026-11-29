//! The Rust port of `packages/core/src/suggestions.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `suggestionTitle` (`packages/core/src/suggestions.ts:86`).
pub fn suggestion_title(pipeline_name: String) -> Result<String, String> {
    let _ = &pipeline_name;
    unimplemented!("port `suggestionTitle` from packages/core/src/suggestions.ts")
}

/// Port of `suggestionBody` (`packages/core/src/suggestions.ts:91`).
pub fn suggestion_body(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `suggestionBody` from packages/core/src/suggestions.ts")
}

/// Port of `divergedLine` (`packages/core/src/suggestions.ts:105`).
pub fn diverged_line(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `divergedLine` from packages/core/src/suggestions.ts")
}

/// Port of `editableWhenDiverged` (`packages/core/src/suggestions.ts:154`).
pub fn editable_when_diverged(channel: String) -> Result<bool, String> {
    let _ = &channel;
    unimplemented!("port `editableWhenDiverged` from packages/core/src/suggestions.ts")
}
