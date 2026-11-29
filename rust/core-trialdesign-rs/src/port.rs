//! The Rust port of `packages/core/src/trialDesign.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `classifyDesignChange` (`packages/core/src/trialDesign.ts:117`).
pub fn classify_design_change(
    approved: serde_json::Value,
    proposed: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&approved, &proposed);
    unimplemented!("port `classifyDesignChange` from packages/core/src/trialDesign.ts")
}
