//! `packages/core/src/trialPlan.ts`: the bindings of rust/core-trialplan-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-trialplan-rs/src/port.rs"]
pub mod port;
#[path = "core_trialplan_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `mockedOutputBody`.
fn mocked_output_body_inner(
    step_name: String,
    result_key: String,
    output: String,
) -> Result<String, String> {
    let out = port::mocked_output_body(step_name, result_key, output)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_trialplan_rs__mockedOutputBody")]
pub fn mocked_output_body(
    step_name: String,
    result_key: String,
    output: String,
) -> Result<String, JsError> {
    mocked_output_body_inner(step_name, result_key, output).map_err(|e| JsError::new(&e))
}

/// `isMockedOutput`.
fn is_mocked_output_inner(comment: String) -> Result<bool, String> {
    let comment = crate::js::from_json(&comment)?;
    let out = port::is_mocked_output(comment)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_trialplan_rs__isMockedOutput")]
pub fn is_mocked_output(comment: String) -> Result<bool, JsError> {
    is_mocked_output_inner(comment).map_err(|e| JsError::new(&e))
}

/// `trialStopChoiceOf`.
fn trial_stop_choice_of_inner(reply: String) -> Result<String, String> {
    let out = port::trial_stop_choice_of(reply)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_trialplan_rs__trialStopChoiceOf")]
pub fn trial_stop_choice_of(reply: String) -> Result<String, JsError> {
    trial_stop_choice_of_inner(reply).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_trialplan_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_trialplan_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_trialplan_rs__rustAnythingWireOut")]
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

static S_IS_MOCKED_OUTPUT_0: wire::Schema = wire::Schema::Dyn;

/// `isMockedOutput` over the binary wire.
#[wasm_bindgen(js_name = "core_trialplan_rs__isMockedOutputWire")]
pub fn is_mocked_output_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let comment: Value = wire::read_value(r, &S_IS_MOCKED_OUTPUT_0)?;
        let out = &port::is_mocked_output(comment)?;
        w.bool(*out);
        Ok(())
    })
}

static S_TRIAL_STOP_CHOICE_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `trialStopChoiceOf` over the binary wire.
#[wasm_bindgen(js_name = "core_trialplan_rs__trialStopChoiceOfWire")]
pub fn trial_stop_choice_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let reply: String = r.string16()?;
        let out = &port::trial_stop_choice_of(reply)?;
        wire::write_value(w, out, &S_TRIAL_STOP_CHOICE_OF_OUT)?;
        Ok(())
    })
}
