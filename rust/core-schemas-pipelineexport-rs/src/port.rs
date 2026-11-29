//! The Rust port of `packages/core/src/schemas/pipelineExport.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `documentBoards` (`packages/core/src/schemas/pipelineExport.ts:956`).
pub fn document_boards(document: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &document;
    unimplemented!("port `documentBoards` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `documentSteps` (`packages/core/src/schemas/pipelineExport.ts:961`).
pub fn document_steps(document: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &document;
    unimplemented!("port `documentSteps` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `boardHolding` (`packages/core/src/schemas/pipelineExport.ts:977`).
pub fn board_holding(
    document: serde_json::Value,
    step_ids: serde_json::Value,
) -> Result<Option<f64>, String> {
    let _ = (&document, &step_ids);
    unimplemented!("port `boardHolding` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `boardWithKey` (`packages/core/src/schemas/pipelineExport.ts:994`).
pub fn board_with_key(
    document: serde_json::Value,
    key: Option<String>,
) -> Result<Option<f64>, String> {
    let _ = (&document, &key);
    unimplemented!("port `boardWithKey` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `sameBoard` (`packages/core/src/schemas/pipelineExport.ts:1009`).
pub fn same_board(
    base: serde_json::Value,
    step_ids: serde_json::Value,
    next: serde_json::Value,
) -> Result<Option<f64>, String> {
    let _ = (&base, &step_ids, &next);
    unimplemented!("port `sameBoard` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `boardDocument` (`packages/core/src/schemas/pipelineExport.ts:1024`).
pub fn board_document(
    document: serde_json::Value,
    index: f64,
) -> Result<serde_json::Value, String> {
    let _ = (&document, &index);
    unimplemented!("port `boardDocument` from packages/core/src/schemas/pipelineExport.ts")
}

/// Port of `roleAskingForAdminGrant` (`packages/core/src/schemas/pipelineExport.ts:1040`).
pub fn role_asking_for_admin_grant(document: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &document;
    unimplemented!(
        "port `roleAskingForAdminGrant` from packages/core/src/schemas/pipelineExport.ts"
    )
}
