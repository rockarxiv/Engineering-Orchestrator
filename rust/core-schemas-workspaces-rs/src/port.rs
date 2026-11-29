//! The Rust port of `packages/core/src/schemas/workspaces.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `isAbsoluteHostPath` (`packages/core/src/schemas/workspaces.ts:71`).
pub fn is_absolute_host_path(path: String) -> Result<bool, String> {
    let _ = &path;
    unimplemented!("port `isAbsoluteHostPath` from packages/core/src/schemas/workspaces.ts")
}

/// Port of `normaliseReviewers` (`packages/core/src/schemas/workspaces.ts:156`).
pub fn normalise_reviewers(entries: Vec<String>) -> Result<serde_json::Value, String> {
    let _ = &entries;
    unimplemented!("port `normaliseReviewers` from packages/core/src/schemas/workspaces.ts")
}

/// Port of `stepWorkspaceChoice` (`packages/core/src/schemas/workspaces.ts:321`).
pub fn step_workspace_choice(workspace_id: Option<String>) -> Result<serde_json::Value, String> {
    let _ = &workspace_id;
    unimplemented!("port `stepWorkspaceChoice` from packages/core/src/schemas/workspaces.ts")
}

/// Port of `parseWorkspaceConfig` (`packages/core/src/schemas/workspaces.ts:382`).
pub fn parse_workspace_config(
    kind: String,
    raw: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&kind, &raw);
    unimplemented!("port `parseWorkspaceConfig` from packages/core/src/schemas/workspaces.ts")
}

/// Port of `declaredOutputs` (`packages/core/src/schemas/workspaces.ts:402`).
pub fn declared_outputs(inputs: Option<serde_json::Value>) -> Result<Vec<String>, String> {
    let _ = &inputs;
    unimplemented!("port `declaredOutputs` from packages/core/src/schemas/workspaces.ts")
}
