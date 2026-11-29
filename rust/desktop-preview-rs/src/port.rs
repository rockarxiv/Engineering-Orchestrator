//! The Rust port of `apps/desktop/src/main/preview.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `wouldHaveSentLine` (`apps/desktop/src/main/preview.ts:44`).
pub fn would_have_sent_line(name: String, inputs: serde_json::Value) -> Result<String, String> {
    let _ = (&name, &inputs);
    unimplemented!("port `wouldHaveSentLine` from apps/desktop/src/main/preview.ts")
}

/// Port of `contextIsPreview` (`apps/desktop/src/main/preview.ts:112`).
pub fn context_is_preview(context: String) -> Result<bool, String> {
    let _ = &context;
    unimplemented!("port `contextIsPreview` from apps/desktop/src/main/preview.ts")
}
