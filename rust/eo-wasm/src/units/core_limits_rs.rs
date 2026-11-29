//! `packages/core/src/limits.ts`: the bindings of rust/core-limits-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-limits-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-limits-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `stepTimeoutMs`.
fn step_timeout_ms_inner(step: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let out = port::step_timeout_ms(step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_limits_rs__stepTimeoutMs")]
pub fn step_timeout_ms(step: String) -> Result<String, JsError> {
    step_timeout_ms_inner(step).map_err(|e| JsError::new(&e))
}

/// `describeDuration`.
fn describe_duration_inner(ms: f64) -> Result<String, String> {
    let out = port::describe_duration(ms)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_limits_rs__describeDuration")]
pub fn describe_duration(ms: f64) -> Result<String, JsError> {
    describe_duration_inner(ms).map_err(|e| JsError::new(&e))
}

/// `timeLimitBoundProblem`.
fn time_limit_bound_problem_inner(input: String) -> Result<Option<String>, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::time_limit_bound_problem(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_limits_rs__timeLimitBoundProblem")]
pub fn time_limit_bound_problem(input: String) -> Result<Option<String>, JsError> {
    time_limit_bound_problem_inner(input).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_limits_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_limits_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_limits_rs__rustAnythingWireOut")]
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

static S_STEP_TIMEOUT_MS_OUT: wire::Schema = wire::Schema::Num;

/// `stepTimeoutMs` over the binary wire.
#[wasm_bindgen(js_name = "core_limits_rs__stepTimeoutMsWire")]
pub fn step_timeout_ms_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::step_timeout_ms(step)?;
        wire::write_value(w, out, &S_STEP_TIMEOUT_MS_OUT)?;
        Ok(())
    })
}

static S_TIME_LIMIT_BOUND_PROBLEM_0: wire::Schema = wire::Schema::Dyn;

/// `timeLimitBoundProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_limits_rs__timeLimitBoundProblemWire")]
pub fn time_limit_bound_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_TIME_LIMIT_BOUND_PROBLEM_0)?;
        let out = &port::time_limit_bound_problem(input)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}
