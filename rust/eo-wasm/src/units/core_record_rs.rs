//! `packages/core/src/record.ts`: the bindings of rust/core-record-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-record-rs/src/port.rs"]
pub mod port;
#[path = "core_record_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `supersededLine`.
fn superseded_line_inner(
    item_key: String,
    by: String,
    to_step_id: String,
) -> Result<String, String> {
    let out = port::superseded_line(item_key, by, to_step_id)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_record_rs__supersededLine")]
pub fn superseded_line(
    item_key: String,
    by: String,
    to_step_id: String,
) -> Result<String, JsError> {
    superseded_line_inner(item_key, by, to_step_id).map_err(|e| JsError::new(&e))
}

/// `claimDroppedLine`.
fn claim_dropped_line_inner(item_key: String, holder: String) -> Result<String, String> {
    let out = port::claim_dropped_line(item_key, holder)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_record_rs__claimDroppedLine")]
pub fn claim_dropped_line(item_key: String, holder: String) -> Result<String, JsError> {
    claim_dropped_line_inner(item_key, holder).map_err(|e| JsError::new(&e))
}

/// `stepRefusalLine`.
fn step_refusal_line_inner(
    item_key: String,
    act: String,
    refusal: String,
    reader_id: String,
) -> Result<String, String> {
    let refusal = crate::js::from_json(&refusal)?;
    let reader_id = crate::js::from_json(&reader_id)?;
    let out = port::step_refusal_line(item_key, act, refusal, reader_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_record_rs__stepRefusalLine")]
pub fn step_refusal_line(
    item_key: String,
    act: String,
    refusal: String,
    reader_id: String,
) -> Result<String, JsError> {
    step_refusal_line_inner(item_key, act, refusal, reader_id).map_err(|e| JsError::new(&e))
}

/// `editAwaitingHoldLine`.
fn edit_awaiting_hold_line_inner(item_key: String, group_name: String) -> Result<String, String> {
    let out = port::edit_awaiting_hold_line(item_key, group_name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_record_rs__editAwaitingHoldLine")]
pub fn edit_awaiting_hold_line(item_key: String, group_name: String) -> Result<String, JsError> {
    edit_awaiting_hold_line_inner(item_key, group_name).map_err(|e| JsError::new(&e))
}

/// `takeoverLine`.
fn takeover_line_inner(taker: String, previous: String) -> Result<String, String> {
    let out = port::takeover_line(taker, previous)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_record_rs__takeoverLine")]
pub fn takeover_line(taker: String, previous: String) -> Result<String, JsError> {
    takeover_line_inner(taker, previous).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_record_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_record_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_record_rs__rustAnythingWireOut")]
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

static S_STEP_REFUSAL_LINE_2: wire::Schema = wire::Schema::Dyn;
static S_STEP_REFUSAL_LINE_3: wire::Schema = wire::Schema::Dyn;
static S_STEP_REFUSAL_LINE_OUT: wire::Schema = wire::Schema::Str16;

/// `stepRefusalLine` over the binary wire.
#[wasm_bindgen(js_name = "core_record_rs__stepRefusalLineWire")]
pub fn step_refusal_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item_key: String = r.string16()?;
        let act: String = r.string16()?;
        let refusal: Value = wire::read_value(r, &S_STEP_REFUSAL_LINE_2)?;
        let reader_id: Value = wire::read_value(r, &S_STEP_REFUSAL_LINE_3)?;
        let out = &port::step_refusal_line(item_key, act, refusal, reader_id)?;
        wire::write_value(w, out, &S_STEP_REFUSAL_LINE_OUT)?;
        Ok(())
    })
}
