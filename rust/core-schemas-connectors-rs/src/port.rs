//! The Rust port of `packages/core/src/schemas/connectors.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `connectorConnected` (`packages/core/src/schemas/connectors.ts:175`).
pub fn connector_connected(
    setup: serde_json::Value,
    secrets_set: Vec<String>,
) -> Result<bool, String> {
    let _ = (&setup, &secrets_set);
    unimplemented!("port `connectorConnected` from packages/core/src/schemas/connectors.ts")
}

/// Port of `connectorProblem` (`packages/core/src/schemas/connectors.ts:188`).
pub fn connector_problem(
    setup: serde_json::Value,
    secrets_set: Vec<String>,
) -> Result<Option<String>, String> {
    let _ = (&setup, &secrets_set);
    unimplemented!("port `connectorProblem` from packages/core/src/schemas/connectors.ts")
}

/// Port of `connectorSetupProblems` (`packages/core/src/schemas/connectors.ts:206`).
pub fn connector_setup_problems(setup: serde_json::Value) -> Result<Vec<String>, String> {
    let _ = &setup;
    unimplemented!("port `connectorSetupProblems` from packages/core/src/schemas/connectors.ts")
}
