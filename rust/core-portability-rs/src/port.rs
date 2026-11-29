//! The Rust port of `packages/core/src/portability.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `portabilityWarnings` (`packages/core/src/portability.ts:152`).
pub fn portability_warnings(code: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &code;
    unimplemented!("port `portabilityWarnings` from packages/core/src/portability.ts")
}
