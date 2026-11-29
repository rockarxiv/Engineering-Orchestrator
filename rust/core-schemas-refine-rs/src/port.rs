//! The Rust port of `packages/core/src/schemas/refine.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `refineChildren` (`packages/core/src/schemas/refine.ts:412`).
pub fn refine_children(value: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &value;
    unimplemented!("port `refineChildren` from packages/core/src/schemas/refine.ts")
}

/// Port of `childSpec` (`packages/core/src/schemas/refine.ts:460`).
pub fn child_spec(
    shape: serde_json::Value,
    child: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&shape, &child);
    unimplemented!("port `childSpec` from packages/core/src/schemas/refine.ts")
}

/// Port of `childrenFromStories` (`packages/core/src/schemas/refine.ts:483`).
pub fn children_from_stories(
    stories: Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &stories;
    unimplemented!("port `childrenFromStories` from packages/core/src/schemas/refine.ts")
}
