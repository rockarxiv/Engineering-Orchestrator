//! The Rust port of `apps/desktop/src/main/stepAgents.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `agentForKind` (`apps/desktop/src/main/stepAgents.ts:24`).
pub fn agent_for_kind(
    agents: Vec<serde_json::Value>,
    kind: Option<String>,
    project_id: Option<String>,
    options: Option<serde_json::Value>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&agents, &kind, &project_id, &options);
    unimplemented!("port `agentForKind` from apps/desktop/src/main/stepAgents.ts")
}

/// Port of `kindCandidates` (`apps/desktop/src/main/stepAgents.ts:46`).
pub fn kind_candidates(
    agents: Vec<serde_json::Value>,
    kind: String,
    project_id: Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&agents, &kind, &project_id);
    unimplemented!("port `kindCandidates` from apps/desktop/src/main/stepAgents.ts")
}

/// Port of `agentNamedForKind` (`apps/desktop/src/main/stepAgents.ts:62`).
pub fn agent_named_for_kind(
    agents: Vec<serde_json::Value>,
    steps: Vec<serde_json::Value>,
    kind: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&agents, &steps, &kind);
    unimplemented!("port `agentNamedForKind` from apps/desktop/src/main/stepAgents.ts")
}

/// Port of `withKind` (`apps/desktop/src/main/stepAgents.ts:81`).
pub fn with_kind(
    agents: Vec<serde_json::Value>,
    step: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&agents, &step);
    unimplemented!("port `withKind` from apps/desktop/src/main/stepAgents.ts")
}

/// Port of `agentNamed` (`apps/desktop/src/main/stepAgents.ts:125`).
pub fn agent_named(
    agents: Vec<serde_json::Value>,
    name: Option<String>,
    project_id: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&agents, &name, &project_id);
    unimplemented!("port `agentNamed` from apps/desktop/src/main/stepAgents.ts")
}
