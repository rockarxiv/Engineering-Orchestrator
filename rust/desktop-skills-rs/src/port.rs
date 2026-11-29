//! The Rust port of `apps/desktop/src/main/skills/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `unifiedDiff` (`apps/desktop/src/main/skills/unifiedDiff.ts:15`).
pub fn unified_diff(
    before: String,
    after: String,
    names: serde_json::Value,
    context: Option<f64>,
) -> Result<String, String> {
    let _ = (&before, &after, &names, &context);
    unimplemented!("port `unifiedDiff` from apps/desktop/src/main/skills/unifiedDiff.ts")
}
