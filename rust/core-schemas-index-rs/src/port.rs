//! The Rust port of `packages/core/src/schemas/index.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `actionDefinitionProviderSchema` (`packages/core/src/schemas/index.ts:218`).
pub fn action_definition_provider_schema(
    definition: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = &definition;
    unimplemented!("port `actionDefinitionProviderSchema` from packages/core/src/schemas/index.ts")
}

/// Port of `stripFieldTagBleed` (`packages/core/src/schemas/index.ts:355`).
pub fn strip_field_tag_bleed(key: String, value: String) -> Result<String, String> {
    let _ = (&key, &value);
    unimplemented!("port `stripFieldTagBleed` from packages/core/src/schemas/index.ts")
}
