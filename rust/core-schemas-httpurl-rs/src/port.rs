//! The Rust port of `packages/core/src/schemas/httpUrl.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `httpUrlFault` (`packages/core/src/schemas/httpUrl.ts:39`).
pub fn http_url_fault(url: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &url;
    unimplemented!("port `httpUrlFault` from packages/core/src/schemas/httpUrl.ts")
}
