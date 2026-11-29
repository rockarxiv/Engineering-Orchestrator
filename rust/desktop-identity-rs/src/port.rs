//! The Rust port of `apps/desktop/src/main/identity/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `humanAuthor` (`apps/desktop/src/main/identity/acting.ts:149`).
pub fn human_author(caller: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &caller;
    unimplemented!("port `humanAuthor` from apps/desktop/src/main/identity/acting.ts")
}

/// Port of `actingDevice` (`apps/desktop/src/main/identity/acting.ts:159`).
pub fn acting_device(caller: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &caller;
    unimplemented!("port `actingDevice` from apps/desktop/src/main/identity/acting.ts")
}

/// Port of `personView` (`apps/desktop/src/main/identity/directory.ts:238`).
pub fn person_view(person: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &person;
    unimplemented!("port `personView` from apps/desktop/src/main/identity/directory.ts")
}
