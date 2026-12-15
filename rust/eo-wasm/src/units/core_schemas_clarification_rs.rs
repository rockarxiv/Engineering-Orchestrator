//! `packages/core/src/schemas/clarification.ts`: the bindings of rust/core-schemas-clarification-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-clarification-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_clarification_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `unwrapOutcome`.
fn unwrap_outcome_inner(raw: String) -> Result<String, String> {
    let raw = crate::js::from_json(&raw)?;
    let out = port::unwrap_outcome(raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_clarification_rs__unwrapOutcome")]
pub fn unwrap_outcome(raw: String) -> Result<String, JsError> {
    unwrap_outcome_inner(raw).map_err(|e| JsError::new(&e))
}

/// `parseIfFenced`.
fn parse_if_fenced_inner(raw: String) -> Result<String, String> {
    let raw = crate::js::from_json(&raw)?;
    let out = port::parse_if_fenced(raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_clarification_rs__parseIfFenced")]
pub fn parse_if_fenced(raw: String) -> Result<String, JsError> {
    parse_if_fenced_inner(raw).map_err(|e| JsError::new(&e))
}

/// `asClarification`.
fn as_clarification_inner(raw: String) -> Result<String, String> {
    let raw = crate::js::from_json(&raw)?;
    let out = port::as_clarification(raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_clarification_rs__asClarification")]
pub fn as_clarification(raw: String) -> Result<String, JsError> {
    as_clarification_inner(raw).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__rustAnythingWireOut")]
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

static S_UNWRAP_OUTCOME_0: wire::Schema = wire::Schema::Dyn;
static S_UNWRAP_OUTCOME_OUT: wire::Schema = wire::Schema::Dyn;

/// `unwrapOutcome` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__unwrapOutcomeWire")]
pub fn unwrap_outcome_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_UNWRAP_OUTCOME_0)?;
        let out = &port::unwrap_outcome(raw)?;
        wire::write_value(w, out, &S_UNWRAP_OUTCOME_OUT)?;
        Ok(())
    })
}

static S_PARSE_IF_FENCED_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_IF_FENCED_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseIfFenced` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__parseIfFencedWire")]
pub fn parse_if_fenced_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_PARSE_IF_FENCED_0)?;
        let out = &port::parse_if_fenced(raw)?;
        wire::write_value(w, out, &S_PARSE_IF_FENCED_OUT)?;
        Ok(())
    })
}

static S_AS_CLARIFICATION_0: wire::Schema = wire::Schema::Dyn;

/// `asClarification` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_clarification_rs__asClarificationWire")]
pub fn as_clarification_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_AS_CLARIFICATION_0)?;
        let out = &port::as_clarification(raw)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}
