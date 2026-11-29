//! The Rust port of `packages/core/src/schemas/clarification.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `unwrapOutcome` (`packages/core/src/schemas/clarification.ts:90`).
pub fn unwrap_outcome(raw: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &raw;
    unimplemented!("port `unwrapOutcome` from packages/core/src/schemas/clarification.ts")
}

/// Port of `parseIfFenced` (`packages/core/src/schemas/clarification.ts:120`).
pub fn parse_if_fenced(raw: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &raw;
    unimplemented!("port `parseIfFenced` from packages/core/src/schemas/clarification.ts")
}

/// Port of `asClarification` (`packages/core/src/schemas/clarification.ts:145`).
pub fn as_clarification(raw: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &raw;
    unimplemented!("port `asClarification` from packages/core/src/schemas/clarification.ts")
}
