//! The Rust port of `apps/desktop/src/main/codeSpan.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `codeSpan` (`apps/desktop/src/main/codeSpan.ts:25`).
pub fn code_span(text: String) -> Result<String, String> {
    let _ = &text;
    unimplemented!("port `codeSpan` from apps/desktop/src/main/codeSpan.ts")
}

/// Port of `cutKeepingCodeSpans` (`apps/desktop/src/main/codeSpan.ts:50`).
pub fn cut_keeping_code_spans(line: String, limit: f64) -> Result<String, String> {
    let _ = (&line, &limit);
    unimplemented!("port `cutKeepingCodeSpans` from apps/desktop/src/main/codeSpan.ts")
}
