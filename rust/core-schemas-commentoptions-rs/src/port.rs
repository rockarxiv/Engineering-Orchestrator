//! The Rust port of `packages/core/src/schemas/commentOptions.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `isCommentAction` (`packages/core/src/schemas/commentOptions.ts:52`).
pub fn is_comment_action(option: serde_json::Value) -> Result<bool, String> {
    let _ = &option;
    unimplemented!("port `isCommentAction` from packages/core/src/schemas/commentOptions.ts")
}

/// Port of `answerOptions` (`packages/core/src/schemas/commentOptions.ts:57`).
pub fn answer_options(options: Option<Vec<serde_json::Value>>) -> Result<Vec<String>, String> {
    let _ = &options;
    unimplemented!("port `answerOptions` from packages/core/src/schemas/commentOptions.ts")
}

/// Port of `actionOptions` (`packages/core/src/schemas/commentOptions.ts:62`).
pub fn action_options(
    options: Option<Vec<serde_json::Value>>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &options;
    unimplemented!("port `actionOptions` from packages/core/src/schemas/commentOptions.ts")
}

/// Port of `parseStoredCommentOptions` (`packages/core/src/schemas/commentOptions.ts:73`).
pub fn parse_stored_comment_options(
    stored: serde_json::Value,
) -> Result<Option<Vec<serde_json::Value>>, String> {
    let _ = &stored;
    unimplemented!(
        "port `parseStoredCommentOptions` from packages/core/src/schemas/commentOptions.ts"
    )
}
