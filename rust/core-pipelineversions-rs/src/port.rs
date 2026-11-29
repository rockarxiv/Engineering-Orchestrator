//! The Rust port of `packages/core/src/pipelineVersions.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `versionLabel` (`packages/core/src/pipelineVersions.ts:76`).
pub fn version_label(number: f64) -> Result<String, String> {
    let _ = &number;
    unimplemented!("port `versionLabel` from packages/core/src/pipelineVersions.ts")
}

/// Port of `moduleUpdateAuthor` (`packages/core/src/pipelineVersions.ts:88`).
pub fn module_update_author(slug: String, number: f64) -> Result<String, String> {
    let _ = (&slug, &number);
    unimplemented!("port `moduleUpdateAuthor` from packages/core/src/pipelineVersions.ts")
}

/// Port of `moduleUpdateOfAuthor` (`packages/core/src/pipelineVersions.ts:97`).
pub fn module_update_of_author(
    created_by: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = &created_by;
    unimplemented!("port `moduleUpdateOfAuthor` from packages/core/src/pipelineVersions.ts")
}

/// Port of `pipelineUpdatedBanner` (`packages/core/src/pipelineVersions.ts:121`).
pub fn pipeline_updated_banner(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `pipelineUpdatedBanner` from packages/core/src/pipelineVersions.ts")
}

/// Port of `ghostColumnLabel` (`packages/core/src/pipelineVersions.ts:139`).
pub fn ghost_column_label(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `ghostColumnLabel` from packages/core/src/pipelineVersions.ts")
}

/// Port of `stepNotInVersionMessage` (`packages/core/src/pipelineVersions.ts:165`).
pub fn step_not_in_version_message(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `stepNotInVersionMessage` from packages/core/src/pipelineVersions.ts")
}

/// Port of `shownEntryRules` (`packages/core/src/pipelineVersions.ts:407`).
pub fn shown_entry_rules(
    rules: Vec<serde_json::Value>,
    module_names: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&rules, &module_names);
    unimplemented!("port `shownEntryRules` from packages/core/src/pipelineVersions.ts")
}

/// Port of `shownEntryRule` (`packages/core/src/pipelineVersions.ts:418`).
pub fn shown_entry_rule(
    rule: serde_json::Value,
    module_names: Option<serde_json::Value>,
    kinds: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&rule, &module_names, &kinds);
    unimplemented!("port `shownEntryRule` from packages/core/src/pipelineVersions.ts")
}

/// Port of `diffVersions` (`packages/core/src/pipelineVersions.ts:492`).
pub fn diff_versions(
    from: serde_json::Value,
    to: serde_json::Value,
    module_names: Option<serde_json::Value>,
    agent_names: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&from, &to, &module_names, &agent_names);
    unimplemented!("port `diffVersions` from packages/core/src/pipelineVersions.ts")
}
