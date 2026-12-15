//! `packages/core/src/planUsage.ts`: the bindings of rust/core-planusage-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-planusage-rs/src/port.rs"]
pub mod port;
#[path = "core_planusage_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `planUsageRuntimeQualifies`.
fn plan_usage_runtime_qualifies_inner(runtime: String) -> Result<bool, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::plan_usage_runtime_qualifies(runtime)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_planusage_rs__planUsageRuntimeQualifies")]
pub fn plan_usage_runtime_qualifies(runtime: String) -> Result<bool, JsError> {
    plan_usage_runtime_qualifies_inner(runtime).map_err(|e| JsError::new(&e))
}

/// `shownPlanWindow`.
fn shown_plan_window_inner(reading: String, now: f64) -> Result<String, String> {
    let reading = crate::js::from_json(&reading)?;
    let out = port::shown_plan_window(reading, now)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_planusage_rs__shownPlanWindow")]
pub fn shown_plan_window(reading: String, now: f64) -> Result<String, JsError> {
    shown_plan_window_inner(reading, now).map_err(|e| JsError::new(&e))
}

/// `nextPlanUsageChange`.
fn next_plan_usage_change_inner(backends: String, now: f64) -> Result<String, String> {
    let backends = crate::js::from_json(&backends)?;
    let out = port::next_plan_usage_change(backends, now)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_planusage_rs__nextPlanUsageChange")]
pub fn next_plan_usage_change(backends: String, now: f64) -> Result<String, JsError> {
    next_plan_usage_change_inner(backends, now).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_planusage_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_planusage_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_planusage_rs__rustAnythingWireOut")]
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

/// `planUsageRuntimeQualifies` over the binary wire.
#[wasm_bindgen(js_name = "core_planusage_rs__planUsageRuntimeQualifiesWire")]
pub fn plan_usage_runtime_qualifies_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::plan_usage_runtime_qualifies(runtime)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SHOWN_PLAN_WINDOW_0: wire::Schema = wire::Schema::Dyn;
static S_SHOWN_PLAN_WINDOW_OUT: wire::Schema = wire::Schema::Obj(&[
    ("window", wire::Schema::Str16),
    ("percent", wire::Schema::OptJs(&wire::Schema::Num)),
    ("tone", wire::Schema::Str16),
    ("refused", wire::Schema::Bool),
    ("resetAt", wire::Schema::OptJs(&wire::Schema::Num)),
]);

/// `shownPlanWindow` over the binary wire.
#[wasm_bindgen(js_name = "core_planusage_rs__shownPlanWindowWire")]
pub fn shown_plan_window_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let reading: Value = wire::read_value(r, &S_SHOWN_PLAN_WINDOW_0)?;
        let now: f64 = r.f64()?;
        let out = &port::shown_plan_window(reading, now)?;
        wire::write_value(w, out, &S_SHOWN_PLAN_WINDOW_OUT)?;
        Ok(())
    })
}

static S_NEXT_PLAN_USAGE_CHANGE_0: wire::Schema = wire::Schema::Dyn;
static S_NEXT_PLAN_USAGE_CHANGE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Num);

/// `nextPlanUsageChange` over the binary wire.
#[wasm_bindgen(js_name = "core_planusage_rs__nextPlanUsageChangeWire")]
pub fn next_plan_usage_change_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let backends: Value = wire::read_value(r, &S_NEXT_PLAN_USAGE_CHANGE_0)?;
        let now: f64 = r.f64()?;
        let out = &port::next_plan_usage_change(backends, now)?;
        wire::write_value(w, out, &S_NEXT_PLAN_USAGE_CHANGE_OUT)?;
        Ok(())
    })
}
