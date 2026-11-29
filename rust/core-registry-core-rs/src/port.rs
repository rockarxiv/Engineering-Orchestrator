//! The Rust port of `packages/core/src/registry/core.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `coreBuiltins` (`packages/core/src/registry/core.ts:83`).
pub fn core_builtins() -> Result<serde_json::Value, String> {
    unimplemented!("port `coreBuiltins` from packages/core/src/registry/core.ts")
}

/// Port of `isCoreBuiltin` (`packages/core/src/registry/core.ts:88`).
pub fn is_core_builtin(action: Option<String>) -> Result<bool, String> {
    let _ = &action;
    unimplemented!("port `isCoreBuiltin` from packages/core/src/registry/core.ts")
}

/// Port of `parseZonedDateTime` (`packages/core/src/registry/core.ts:155`).
pub fn parse_zoned_date_time(text: String) -> Result<Option<f64>, String> {
    let _ = &text;
    unimplemented!("port `parseZonedDateTime` from packages/core/src/registry/core.ts")
}

/// Port of `waitUntilMoment` (`packages/core/src/registry/core.ts:211`).
pub fn wait_until_moment(
    inputs: serde_json::Value,
    spec: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&inputs, &spec);
    unimplemented!("port `waitUntilMoment` from packages/core/src/registry/core.ts")
}
