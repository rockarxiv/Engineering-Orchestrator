//! The Rust port of `packages/core/src/schemas/outputSchema.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `dialectOf` (`packages/core/src/schemas/outputSchema.ts:99`).
pub fn dialect_of(document: serde_json::Value) -> Result<String, String> {
    let _ = &document;
    unimplemented!("port `dialectOf` from packages/core/src/schemas/outputSchema.ts")
}

/// Port of `formatIssues` (`packages/core/src/schemas/outputSchema.ts:314`).
pub fn format_issues(issues: Vec<serde_json::Value>) -> Result<String, String> {
    let _ = &issues;
    unimplemented!("port `formatIssues` from packages/core/src/schemas/outputSchema.ts")
}
