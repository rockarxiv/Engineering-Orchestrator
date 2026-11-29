//! The Rust port of `packages/core/src/trialPublish.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `resolvedGraphChanges` (`packages/core/src/trialPublish.ts:178`).
pub fn resolved_graph_changes(
    before: serde_json::Value,
    after: serde_json::Value,
    agent_names: Option<serde_json::Value>,
) -> Result<Vec<String>, String> {
    let _ = (&before, &after, &agent_names);
    unimplemented!("port `resolvedGraphChanges` from packages/core/src/trialPublish.ts")
}
