//! `apps/desktop/src/main/codeSpan.ts`: the bindings of rust/desktop-codespan-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-codespan-rs/src/port.rs"]
pub mod port;
#[path = "desktop_codespan_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `codeSpan`.
fn code_span_inner(text: String) -> Result<String, String> {
    let out = port::code_span(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_codespan_rs__codeSpan")]
pub fn code_span(text: String) -> Result<String, JsError> {
    code_span_inner(text).map_err(|e| JsError::new(&e))
}

/// `cutKeepingCodeSpans`.
fn cut_keeping_code_spans_inner(line: String, limit: f64) -> Result<String, String> {
    let line = crate::js::from_json(&line)?;
    let out = port::cut_keeping_code_spans(line, limit)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_codespan_rs__cutKeepingCodeSpans")]
pub fn cut_keeping_code_spans(line: String, limit: f64) -> Result<String, JsError> {
    cut_keeping_code_spans_inner(line, limit).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_codespan_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_codespan_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_codespan_rs__rustAnythingWireOut")]
pub fn rust_anything_wire_out() -> u32 {
    WIRE_OUT.with(|b| b.borrow().as_ptr() as usize as u32)
}

/// Reads `len` argument bytes, runs `f`, and keeps its result for `rustAnythingWireOut`.
fn wire_io(
    len: u32,
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> Result<u32, JsError> {
    let input = WIRE_IN.with(|b| std::mem::take(&mut *b.borrow_mut()));
    let mut w = wire::Writer::default();
    let result = f(
        &mut wire::Reader::new(&input[..(len as usize).min(input.len())]),
        &mut w,
    );
    WIRE_IN.with(|b| *b.borrow_mut() = input);
    match result {
        // A result of another shape than the TS type: JS runs the call through JSON.
        Err(e) if e.starts_with(wire::MISMATCH) => return Ok(u32::MAX),
        other => other.map_err(|e| JsError::new(&e))?,
    }
    let n = w.0.len();
    WIRE_OUT.with(|b| *b.borrow_mut() = w.0);
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

static S_CUT_KEEPING_CODE_SPANS_0: wire::Schema = wire::Schema::Dyn;
static S_CUT_KEEPING_CODE_SPANS_OUT: wire::Schema = wire::Schema::Str16;

/// `cutKeepingCodeSpans` over the binary wire.
#[wasm_bindgen(js_name = "desktop_codespan_rs__cutKeepingCodeSpansWire")]
pub fn cut_keeping_code_spans_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let line: Value = wire::read_value(r, &S_CUT_KEEPING_CODE_SPANS_0)?;
        let limit: f64 = r.f64()?;
        let out = &port::cut_keeping_code_spans(line, limit)?;
        wire::write_value(w, out, &S_CUT_KEEPING_CODE_SPANS_OUT)?;
        Ok(())
    })
}
