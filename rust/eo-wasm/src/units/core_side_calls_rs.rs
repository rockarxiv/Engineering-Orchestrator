//! `packages/core/src/side-calls.ts`: the bindings of rust/core-side-calls-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-side-calls-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-side-calls-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `sideCallModelOfSystemAgent`.
fn side_call_model_of_system_agent_inner(agent: String, config: String) -> Result<String, String> {
    let agent = crate::js::from_json(&agent)?;
    let config = crate::js::from_json(&config)?;
    let out = port::side_call_model_of_system_agent(agent, config)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_side_calls_rs__sideCallModelOfSystemAgent")]
pub fn side_call_model_of_system_agent(agent: String, config: String) -> Result<String, JsError> {
    side_call_model_of_system_agent_inner(agent, config).map_err(|e| JsError::new(&e))
}

/// `spendGroupOf`.
fn spend_group_of_inner(purpose: String) -> Result<String, String> {
    let purpose = crate::js::from_json(&purpose)?;
    let out = port::spend_group_of(purpose)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_side_calls_rs__spendGroupOf")]
pub fn spend_group_of(purpose: String) -> Result<String, JsError> {
    spend_group_of_inner(purpose).map_err(|e| JsError::new(&e))
}

/// `centsOfMicrocents`.
fn cents_of_microcents_inner(microcents: f64) -> Result<f64, String> {
    let out = port::cents_of_microcents(microcents)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_side_calls_rs__centsOfMicrocents")]
pub fn cents_of_microcents(microcents: f64) -> Result<f64, JsError> {
    cents_of_microcents_inner(microcents).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_side_calls_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_side_calls_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_side_calls_rs__rustAnythingWireOut")]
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

static S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_0: wire::Schema = wire::Schema::Dyn;
static S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_1: wire::Schema = wire::Schema::Dyn;
static S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_OUT: wire::Schema = wire::Schema::Obj(&[
    ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("reasoningEffort", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `sideCallModelOfSystemAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_side_calls_rs__sideCallModelOfSystemAgentWire")]
pub fn side_call_model_of_system_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_0)?;
        let config: Value = wire::read_value(r, &S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_1)?;
        let out = &port::side_call_model_of_system_agent(agent, config)?;
        wire::write_value(w, out, &S_SIDE_CALL_MODEL_OF_SYSTEM_AGENT_OUT)?;
        Ok(())
    })
}

static S_SPEND_GROUP_OF_0: wire::Schema = wire::Schema::Dyn;
static S_SPEND_GROUP_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `spendGroupOf` over the binary wire.
#[wasm_bindgen(js_name = "core_side_calls_rs__spendGroupOfWire")]
pub fn spend_group_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let purpose: Value = wire::read_value(r, &S_SPEND_GROUP_OF_0)?;
        let out = &port::spend_group_of(purpose)?;
        wire::write_value(w, out, &S_SPEND_GROUP_OF_OUT)?;
        Ok(())
    })
}
