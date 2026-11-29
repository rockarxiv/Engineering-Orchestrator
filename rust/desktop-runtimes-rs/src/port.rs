//! The Rust port of `apps/desktop/src/main/runtimes/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `runtimeSignedIn` (`apps/desktop/src/main/runtimes/signedIn.ts:31`).
pub fn runtime_signed_in(runtime: serde_json::Value) -> Result<(), String> {
    let _ = &runtime;
    unimplemented!("port `runtimeSignedIn` from apps/desktop/src/main/runtimes/signedIn.ts")
}

/// Port of `isSafeEntryPath` (`apps/desktop/src/main/runtimes/tar.ts:90`).
pub fn is_safe_entry_path(path: String) -> Result<bool, String> {
    let _ = &path;
    unimplemented!("port `isSafeEntryPath` from apps/desktop/src/main/runtimes/tar.ts")
}
