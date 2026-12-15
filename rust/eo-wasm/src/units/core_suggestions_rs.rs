//! `packages/core/src/suggestions.ts`: the bindings of rust/core-suggestions-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-suggestions-rs/src/port.rs"]
pub mod port;
#[path = "core_suggestions_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `suggestionTitle`.
fn suggestion_title_inner(pipeline_name: String) -> Result<String, String> {
    let out = port::suggestion_title(pipeline_name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_suggestions_rs__suggestionTitle")]
pub fn suggestion_title(pipeline_name: String) -> Result<String, JsError> {
    suggestion_title_inner(pipeline_name).map_err(|e| JsError::new(&e))
}

/// `suggestionBody`.
fn suggestion_body_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::suggestion_body(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_suggestions_rs__suggestionBody")]
pub fn suggestion_body(input: String) -> Result<String, JsError> {
    suggestion_body_inner(input).map_err(|e| JsError::new(&e))
}

/// `divergedLine`.
fn diverged_line_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::diverged_line(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_suggestions_rs__divergedLine")]
pub fn diverged_line(input: String) -> Result<String, JsError> {
    diverged_line_inner(input).map_err(|e| JsError::new(&e))
}

/// `editableWhenDiverged`.
fn editable_when_diverged_inner(channel: String) -> Result<bool, String> {
    let out = port::editable_when_diverged(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_suggestions_rs__editableWhenDiverged")]
pub fn editable_when_diverged(channel: String) -> Result<bool, JsError> {
    editable_when_diverged_inner(channel).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_suggestions_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_suggestions_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_suggestions_rs__rustAnythingWireOut")]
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

static S_SUGGESTION_BODY_0: wire::Schema = wire::Schema::Dyn;

/// `suggestionBody` over the binary wire.
#[wasm_bindgen(js_name = "core_suggestions_rs__suggestionBodyWire")]
pub fn suggestion_body_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_SUGGESTION_BODY_0)?;
        let out = &port::suggestion_body(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_DIVERGED_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `divergedLine` over the binary wire.
#[wasm_bindgen(js_name = "core_suggestions_rs__divergedLineWire")]
pub fn diverged_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_DIVERGED_LINE_0)?;
        let out = &port::diverged_line(input)?;
        w.string16(out);
        Ok(())
    })
}
