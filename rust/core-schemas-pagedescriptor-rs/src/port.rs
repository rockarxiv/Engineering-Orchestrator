//! The Rust port of `packages/core/src/schemas/pageDescriptor.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `proposedItemPath` (`packages/core/src/schemas/pageDescriptor.ts:83`).
pub fn proposed_item_path(message_id: String, index: f64) -> Result<String, String> {
    let _ = (&message_id, &index);
    unimplemented!("port `proposedItemPath` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `pipelineChangesPath` (`packages/core/src/schemas/pageDescriptor.ts:116`).
pub fn pipeline_changes_path(
    pipeline_id: String,
    compared: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&pipeline_id, &compared);
    unimplemented!("port `pipelineChangesPath` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `changesShown` (`packages/core/src/schemas/pageDescriptor.ts:150`).
pub fn changes_shown(compared: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &compared;
    unimplemented!("port `changesShown` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `assistPageRouteOf` (`packages/core/src/schemas/pageDescriptor.ts:239`).
pub fn assist_page_route_of(page: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &page;
    unimplemented!("port `assistPageRouteOf` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `assistPageSubjectOf` (`packages/core/src/schemas/pageDescriptor.ts:259`).
pub fn assist_page_subject_of(
    page: serde_json::Value,
    implied: Option<serde_json::Value>,
) -> Result<Option<String>, String> {
    let _ = (&page, &implied);
    unimplemented!("port `assistPageSubjectOf` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `isChatHomeRoute` (`packages/core/src/schemas/pageDescriptor.ts:319`).
pub fn is_chat_home_route(pathname: String) -> Result<bool, String> {
    let _ = &pathname;
    unimplemented!("port `isChatHomeRoute` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `isCanvasWindowSearch` (`packages/core/src/schemas/pageDescriptor.ts:339`).
pub fn is_canvas_window_search(search: String) -> Result<bool, String> {
    let _ = &search;
    unimplemented!("port `isCanvasWindowSearch` from packages/core/src/schemas/pageDescriptor.ts")
}

/// Port of `pageDescriptorFor` (`packages/core/src/schemas/pageDescriptor.ts:358`).
pub fn page_descriptor_for(pathname: String) -> Result<serde_json::Value, String> {
    let _ = &pathname;
    unimplemented!("port `pageDescriptorFor` from packages/core/src/schemas/pageDescriptor.ts")
}
