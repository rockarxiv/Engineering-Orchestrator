//! The Rust port of `apps/desktop/src/main/roles/pipelineRead.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `pipelineReadToolOf` (`apps/desktop/src/main/roles/pipelineRead.ts:211`).
pub fn pipeline_read_tool_of(name: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &name;
    unimplemented!("port `pipelineReadToolOf` from apps/desktop/src/main/roles/pipelineRead.ts")
}

/// Port of `adminToolOf` (`apps/desktop/src/main/roles/pipelineRead.ts:226`).
pub fn admin_tool_of(name: String) -> Result<Option<String>, String> {
    let _ = &name;
    unimplemented!("port `adminToolOf` from apps/desktop/src/main/roles/pipelineRead.ts")
}

/// Port of `pipelineReadVerdict` (`apps/desktop/src/main/roles/pipelineRead.ts:296`).
pub fn pipeline_read_verdict(
    events: Vec<serde_json::Value>,
    pipeline_id: String,
) -> Result<serde_json::Value, String> {
    let _ = (&events, &pipeline_id);
    unimplemented!("port `pipelineReadVerdict` from apps/desktop/src/main/roles/pipelineRead.ts")
}
