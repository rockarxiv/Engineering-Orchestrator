//! The Rust port of `apps/desktop/src/main/jobs/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `fillTemplate` (`apps/desktop/src/main/jobs/template.ts:35`).
pub fn fill_template(text: String, blanks: serde_json::Value) -> Result<String, String> {
    let _ = (&text, &blanks);
    unimplemented!("port `fillTemplate` from apps/desktop/src/main/jobs/template.ts")
}
