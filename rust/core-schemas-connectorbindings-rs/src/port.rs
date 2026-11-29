//! The Rust port of `packages/core/src/schemas/connectorBindings.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `isJiraBound` (`packages/core/src/schemas/connectorBindings.ts:81`).
pub fn is_jira_bound(config: Option<serde_json::Value>) -> Result<bool, String> {
    let _ = &config;
    unimplemented!("port `isJiraBound` from packages/core/src/schemas/connectorBindings.ts")
}

/// Port of `connectorDefinition` (`packages/core/src/schemas/connectorBindings.ts:152`).
pub fn connector_definition(slug: String) -> Result<serde_json::Value, String> {
    let _ = &slug;
    unimplemented!("port `connectorDefinition` from packages/core/src/schemas/connectorBindings.ts")
}
