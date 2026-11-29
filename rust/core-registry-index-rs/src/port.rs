//! The Rust port of `packages/core/src/registry/index.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `qualifiedItemType` (`packages/core/src/registry/index.ts:368`).
pub fn qualified_item_type(r#ref: serde_json::Value) -> Result<String, String> {
    let _ = &r#ref;
    unimplemented!("port `qualifiedItemType` from packages/core/src/registry/index.ts")
}

/// Port of `parseQualifiedItemType` (`packages/core/src/registry/index.ts:386`).
pub fn parse_qualified_item_type(qualified: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &qualified;
    unimplemented!("port `parseQualifiedItemType` from packages/core/src/registry/index.ts")
}

/// Port of `actionSettingsOf` (`packages/core/src/registry/index.ts:1452`).
pub fn action_settings_of(rows: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &rows;
    unimplemented!("port `actionSettingsOf` from packages/core/src/registry/index.ts")
}
