//! The Rust port of `packages/core/src/stepBrief.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `storedBrief` (`packages/core/src/stepBrief.ts:56`).
pub fn stored_brief(value: serde_json::Value) -> Result<Option<Vec<serde_json::Value>>, String> {
    let _ = &value;
    unimplemented!("port `storedBrief` from packages/core/src/stepBrief.ts")
}

/// Port of `isCommentKind` (`packages/core/src/stepBrief.ts:84`).
pub fn is_comment_kind(kind: String) -> Result<bool, String> {
    let _ = &kind;
    unimplemented!("port `isCommentKind` from packages/core/src/stepBrief.ts")
}

/// Port of `briefPartWords` (`packages/core/src/stepBrief.ts:93`).
pub fn brief_part_words(
    part: serde_json::Value,
    step_names: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&part, &step_names);
    unimplemented!("port `briefPartWords` from packages/core/src/stepBrief.ts")
}

/// Port of `briefWords` (`packages/core/src/stepBrief.ts:101`).
pub fn brief_words(
    brief: Option<Vec<serde_json::Value>>,
    step_names: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&brief, &step_names);
    unimplemented!("port `briefWords` from packages/core/src/stepBrief.ts")
}
