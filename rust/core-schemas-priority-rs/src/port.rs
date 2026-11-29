//! The Rust port of `packages/core/src/schemas/priority.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `priorityLabel` (`packages/core/src/schemas/priority.ts:33`).
pub fn priority_label(priority: f64) -> Result<String, String> {
    let _ = &priority;
    unimplemented!("port `priorityLabel` from packages/core/src/schemas/priority.ts")
}
