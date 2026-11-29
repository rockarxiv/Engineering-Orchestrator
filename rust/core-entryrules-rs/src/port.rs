//! The Rust port of `packages/core/src/entryRules.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `hasEntryValue` (`packages/core/src/entryRules.ts:95`).
pub fn has_entry_value(value: serde_json::Value) -> Result<bool, String> {
    let _ = &value;
    unimplemented!("port `hasEntryValue` from packages/core/src/entryRules.ts")
}

/// Port of `entryRuleWords` (`packages/core/src/entryRules.ts:111`).
pub fn entry_rule_words(
    rule: serde_json::Value,
    kinds: Option<serde_json::Value>,
    module_names: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&rule, &kinds, &module_names);
    unimplemented!("port `entryRuleWords` from packages/core/src/entryRules.ts")
}

/// Port of `entryRefusalSentence` (`packages/core/src/entryRules.ts:129`).
pub fn entry_refusal_sentence(pipeline_name: String, words: Vec<String>) -> Result<String, String> {
    let _ = (&pipeline_name, &words);
    unimplemented!("port `entryRefusalSentence` from packages/core/src/entryRules.ts")
}

/// Port of `entryCheckManifestProblems` (`packages/core/src/entryRules.ts:143`).
pub fn entry_check_manifest_problems(manifest: serde_json::Value) -> Result<Vec<String>, String> {
    let _ = &manifest;
    unimplemented!("port `entryCheckManifestProblems` from packages/core/src/entryRules.ts")
}
