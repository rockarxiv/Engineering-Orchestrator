//! The Rust port of `packages/core/src/schemas/environmentVariables.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `reservedEnvironmentVariableProblem` (`packages/core/src/schemas/environmentVariables.ts:79`).
pub fn reserved_environment_variable_problem(name: String) -> Result<Option<String>, String> {
    let _ = &name;
    unimplemented!(
        "port `reservedEnvironmentVariableProblem` from packages/core/src/schemas/environmentVariables.ts"
    )
}

/// Port of `withoutReservedEnvironmentVariables` (`packages/core/src/schemas/environmentVariables.ts:102`).
pub fn without_reserved_environment_variables(
    variables: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = &variables;
    unimplemented!(
        "port `withoutReservedEnvironmentVariables` from packages/core/src/schemas/environmentVariables.ts"
    )
}
