//! JS bindings for `packages/core/src/schemas/outputSchema.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `dialectOf`.
fn dialect_of_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::dialect_of(document)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "dialectOf")]
pub fn dialect_of(document: String) -> Result<String, JsError> {
    dialect_of_inner(document).map_err(|e| JsError::new(&e))
}

/// `formatIssues`.
fn format_issues_inner(issues: String) -> Result<String, String> {
    let issues = crate::js::from_json(&issues)?;
    let out = port::format_issues(issues)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "formatIssues")]
pub fn format_issues(issues: String) -> Result<String, JsError> {
    format_issues_inner(issues).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "rustAnythingWireOut")]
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

static S_DIALECT_OF_0: wire::Schema = wire::Schema::Dyn;

/// `dialectOf` over the binary wire.
#[wasm_bindgen(js_name = "dialectOfWire")]
pub fn dialect_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_DIALECT_OF_0)?;
        let out = &port::dialect_of(document)?;
        w.string16(out);
        Ok(())
    })
}

static S_FORMAT_ISSUES_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("path", wire::Schema::List(&wire::Schema::Dyn)),
    ("message", wire::Schema::Str16),
]));

/// `formatIssues` over the binary wire.
#[wasm_bindgen(js_name = "formatIssuesWire")]
pub fn format_issues_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let issues: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_FORMAT_ISSUES_0.inner()))?;
        let out = &port::format_issues(issues)?;
        w.string16(out);
        Ok(())
    })
}
