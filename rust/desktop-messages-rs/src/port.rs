//! The Rust port of `apps/desktop/src/main/messages/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `messageHandlerOf` (`apps/desktop/src/main/messages/messages.ts:62`).
pub fn message_handler_of(payload: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &payload;
    unimplemented!("port `messageHandlerOf` from apps/desktop/src/main/messages/messages.ts")
}
