//! The Rust port of `packages/core/src/schemas/verification.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `saysWhatIsChecked` (`packages/core/src/schemas/verification.ts:138`).
pub fn says_what_is_checked(
    steps: Vec<serde_json::Value>,
    verification: Vec<serde_json::Value>,
) -> Result<bool, String> {
    let _ = (&steps, &verification);
    unimplemented!("port `saysWhatIsChecked` from packages/core/src/schemas/verification.ts")
}

/// Port of `namesAnOwner` (`packages/core/src/schemas/verification.ts:170`).
pub fn names_an_owner(
    step: serde_json::Value,
    verification: Vec<serde_json::Value>,
) -> Result<bool, String> {
    let _ = (&step, &verification);
    unimplemented!("port `namesAnOwner` from packages/core/src/schemas/verification.ts")
}

/// Port of `verificationLine` (`packages/core/src/schemas/verification.ts:174`).
pub fn verification_line(
    step: serde_json::Value,
    verification: Vec<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&step, &verification);
    unimplemented!("port `verificationLine` from packages/core/src/schemas/verification.ts")
}
