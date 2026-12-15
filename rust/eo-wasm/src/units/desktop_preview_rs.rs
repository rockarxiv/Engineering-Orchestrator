//! `apps/desktop/src/main/preview.ts`: the bindings of rust/desktop-preview-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-preview-rs/src/port.rs"]
pub mod port;
#[path = "desktop_preview_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `wouldHaveSentLine`.
fn would_have_sent_line_inner(name: String, inputs: String) -> Result<String, String> {
    let inputs = crate::js::from_json(&inputs)?;
    let out = port::would_have_sent_line(name, inputs)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_preview_rs__wouldHaveSentLine")]
pub fn would_have_sent_line(name: String, inputs: String) -> Result<String, JsError> {
    would_have_sent_line_inner(name, inputs).map_err(|e| JsError::new(&e))
}

/// `contextIsPreview`.
fn context_is_preview_inner(context: String) -> Result<bool, String> {
    let out = port::context_is_preview(context)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_preview_rs__contextIsPreview")]
pub fn context_is_preview(context: String) -> Result<bool, JsError> {
    context_is_preview_inner(context).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_preview_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_preview_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_preview_rs__rustAnythingWireOut")]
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

static S_WOULD_HAVE_SENT_LINE_1: wire::Schema = wire::Schema::Dyn;

/// `wouldHaveSentLine` over the binary wire.
#[wasm_bindgen(js_name = "desktop_preview_rs__wouldHaveSentLineWire")]
pub fn would_have_sent_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let inputs: serde_json::Value = wire::read_value(r, &S_WOULD_HAVE_SENT_LINE_1)?;
        let out = &port::would_have_sent_line(name, inputs)?;
        w.string16(out);
        Ok(())
    })
}
