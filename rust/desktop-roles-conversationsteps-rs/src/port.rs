//! The Rust port of `apps/desktop/src/main/roles/conversationSteps.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `conversationTurnOptions` (`apps/desktop/src/main/roles/conversationSteps.ts:124`).
pub fn conversation_turn_options(item: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &item;
    unimplemented!(
        "port `conversationTurnOptions` from apps/desktop/src/main/roles/conversationSteps.ts"
    )
}
