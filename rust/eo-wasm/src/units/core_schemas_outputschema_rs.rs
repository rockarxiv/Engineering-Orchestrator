//! `packages/core/src/schemas/outputSchema.ts`: the bindings of rust/core-schemas-outputschema-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-outputschema-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_outputschema_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `dialectOf`.
fn dialect_of_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::dialect_of(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__dialectOf")]
pub fn dialect_of(document: String) -> Result<String, JsError> {
    dialect_of_inner(document).map_err(|e| JsError::new(&e))
}

/// `formatIssues`.
fn format_issues_inner(issues: String) -> Result<String, String> {
    let issues = crate::js::from_json(&issues)?;
    let out = port::format_issues(issues)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__formatIssues")]
pub fn format_issues(issues: String) -> Result<String, JsError> {
    format_issues_inner(issues).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__rustAnythingWireOut")]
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
static S_DIALECT_OF_OUT: wire::Schema = wire::Schema::Str16;

/// `dialectOf` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__dialectOfWire")]
pub fn dialect_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_DIALECT_OF_0)?;
        let out = &port::dialect_of(document)?;
        wire::write_value(w, out, &S_DIALECT_OF_OUT)?;
        Ok(())
    })
}

static S_FORMAT_ISSUES_0: wire::Schema = wire::Schema::Dyn;

/// `formatIssues` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_outputschema_rs__formatIssuesWire")]
pub fn format_issues_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let issues: Value = wire::read_value(r, &S_FORMAT_ISSUES_0)?;
        let out = &port::format_issues(issues)?;
        w.string16(out);
        Ok(())
    })
}
