//! The Rust port of `packages/core/src/execution.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `parsedResultOf` (`packages/core/src/execution.ts:48`).
pub fn parsed_result_of(result: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &result;
    unimplemented!("port `parsedResultOf` from packages/core/src/execution.ts")
}
