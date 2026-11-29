//! `packages/core/src/people.ts`: the bindings of rust/core-people-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-people-rs/src/port.rs"]
pub mod port;
#[path = "core_people_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `waitingOnLabel`.
fn waiting_on_label_inner(waiting_on: String) -> Result<String, String> {
    let waiting_on = crate::js::from_json(&waiting_on)?;
    let out = port::waiting_on_label(waiting_on)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_people_rs__waitingOnLabel")]
pub fn waiting_on_label(waiting_on: String) -> Result<String, JsError> {
    waiting_on_label_inner(waiting_on).map_err(|e| JsError::new(&e))
}

/// `firstName`.
fn first_name_inner(name: String) -> Result<String, String> {
    let out = port::first_name(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_people_rs__firstName")]
pub fn first_name(name: String) -> Result<String, JsError> {
    first_name_inner(name).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_people_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_people_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_people_rs__rustAnythingWireOut")]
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

static S_WAITING_ON_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `waitingOnLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_people_rs__waitingOnLabelWire")]
pub fn waiting_on_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let waiting_on: serde_json::Value = wire::read_value(r, &S_WAITING_ON_LABEL_0)?;
        let out = &port::waiting_on_label(waiting_on)?;
        w.string16(out);
        Ok(())
    })
}
