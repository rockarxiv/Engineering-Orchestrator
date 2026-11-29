//! The Rust port of `packages/core/src/schemas/intake.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `specFromAnswer` (`packages/core/src/schemas/intake.ts:237`).
pub fn spec_from_answer(
    shape: serde_json::Value,
    answer: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&shape, &answer);
    unimplemented!("port `specFromAnswer` from packages/core/src/schemas/intake.ts")
}
