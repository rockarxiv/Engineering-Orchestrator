//! The Rust port of `packages/core/src/schemas/modules.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `moduleTestShortfalls` (`packages/core/src/schemas/modules.ts:502`).
pub fn module_test_shortfalls(module: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &module;
    unimplemented!("port `moduleTestShortfalls` from packages/core/src/schemas/modules.ts")
}

/// Port of `describeModuleTestShortfall` (`packages/core/src/schemas/modules.ts:514`).
pub fn describe_module_test_shortfall(shortfall: serde_json::Value) -> Result<String, String> {
    let _ = &shortfall;
    unimplemented!("port `describeModuleTestShortfall` from packages/core/src/schemas/modules.ts")
}

/// Port of `moduleInputProblems` (`packages/core/src/schemas/modules.ts:656`).
pub fn module_input_problems(
    manifest: serde_json::Value,
    configured: serde_json::Value,
) -> Result<Vec<String>, String> {
    let _ = (&manifest, &configured);
    unimplemented!("port `moduleInputProblems` from packages/core/src/schemas/modules.ts")
}

/// Port of `declaredStepInputs` (`packages/core/src/schemas/modules.ts:677`).
pub fn declared_step_inputs(
    manifest: serde_json::Value,
    configured: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&manifest, &configured);
    unimplemented!("port `declaredStepInputs` from packages/core/src/schemas/modules.ts")
}
