//! JS bindings for `apps/desktop/src/main/codeSpan.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;
pub mod utf16;

/// `codeSpan`.
fn code_span_inner(text: String) -> Result<String, String> {
    let out = port::code_span(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "codeSpan")]
pub fn code_span(text: String) -> Result<String, JsError> {
    code_span_inner(text).map_err(|e| JsError::new(&e))
}

/// `cutKeepingCodeSpans`.
fn cut_keeping_code_spans_inner(line: String, limit: f64) -> Result<String, String> {
    let out = port::cut_keeping_code_spans(line, limit)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "cutKeepingCodeSpans")]
pub fn cut_keeping_code_spans(line: String, limit: f64) -> Result<String, JsError> {
    cut_keeping_code_spans_inner(line, limit).map_err(|e| JsError::new(&e))
}
