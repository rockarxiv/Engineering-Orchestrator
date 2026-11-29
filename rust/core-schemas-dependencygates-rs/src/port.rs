//! The Rust port of `packages/core/src/schemas/dependencyGates.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `dependencyOnItem` (`packages/core/src/schemas/dependencyGates.ts:59`).
pub fn dependency_on_item(entry: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &entry;
    unimplemented!("port `dependencyOnItem` from packages/core/src/schemas/dependencyGates.ts")
}

/// Port of `dependencyOnStory` (`packages/core/src/schemas/dependencyGates.ts:65`).
pub fn dependency_on_story(entry: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &entry;
    unimplemented!("port `dependencyOnStory` from packages/core/src/schemas/dependencyGates.ts")
}

/// Port of `gateInWords` (`packages/core/src/schemas/dependencyGates.ts:75`).
pub fn gate_in_words(
    dependency_key: String,
    wait: serde_json::Value,
    step_name: Option<String>,
) -> Result<String, String> {
    let _ = (&dependency_key, &wait, &step_name);
    unimplemented!("port `gateInWords` from packages/core/src/schemas/dependencyGates.ts")
}
