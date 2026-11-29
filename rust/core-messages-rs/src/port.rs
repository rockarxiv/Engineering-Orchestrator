//! The Rust port of `packages/core/src/messages.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `handledByWords` (`packages/core/src/messages.ts:48`).
pub fn handled_by_words(
    by: serde_json::Value,
    to_the_person: Option<bool>,
) -> Result<String, String> {
    let _ = (&by, &to_the_person);
    unimplemented!("port `handledByWords` from packages/core/src/messages.ts")
}

/// Port of `messageHandledWords` (`packages/core/src/messages.ts:98`).
pub fn message_handled_words(
    message: serde_json::Value,
    to_the_person: Option<bool>,
) -> Result<Option<String>, String> {
    let _ = (&message, &to_the_person);
    unimplemented!("port `messageHandledWords` from packages/core/src/messages.ts")
}
