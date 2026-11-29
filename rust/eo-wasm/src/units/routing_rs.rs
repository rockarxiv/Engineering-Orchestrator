//! `packages/engine/src/routing.ts`: the bindings of rust/routing-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../routing-rs/src/port.rs"]
pub mod port;
#[path = "../../../routing-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `resolveRoute`.
fn resolve_route_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::resolve_route(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "routing_rs__resolveRoute")]
pub fn resolve_route(input: String) -> Result<String, JsError> {
    resolve_route_inner(input).map_err(|e| JsError::new(&e))
}

/// `declaredResults`.
fn declared_results_inner(step_id: String, routes: String) -> Result<String, String> {
    let step_id = crate::js::from_json(&step_id)?;
    let routes = crate::js::from_json(&routes)?;
    let out = port::declared_results(step_id, routes)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "routing_rs__declaredResults")]
pub fn declared_results(step_id: String, routes: String) -> Result<String, JsError> {
    declared_results_inner(step_id, routes).map_err(|e| JsError::new(&e))
}

/// `resultUnlessUnchangedSinceApproval`.
fn result_unless_unchanged_since_approval_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::result_unless_unchanged_since_approval(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "routing_rs__resultUnlessUnchangedSinceApproval")]
pub fn result_unless_unchanged_since_approval(input: String) -> Result<String, JsError> {
    result_unless_unchanged_since_approval_inner(input).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "routing_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "routing_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "routing_rs__rustAnythingWireOut")]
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

static S_RESOLVE_ROUTE_0: wire::Schema = wire::Schema::Dyn;
static S_RESOLVE_ROUTE_OUT: wire::Schema = wire::Schema::Dyn;

/// `resolveRoute` over the binary wire.
#[wasm_bindgen(js_name = "routing_rs__resolveRouteWire")]
pub fn resolve_route_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_RESOLVE_ROUTE_0)?;
        let out = &port::resolve_route(input)?;
        wire::write_value(w, out, &S_RESOLVE_ROUTE_OUT)?;
        Ok(())
    })
}

static S_DECLARED_RESULTS_0: wire::Schema = wire::Schema::Dyn;
static S_DECLARED_RESULTS_1: wire::Schema = wire::Schema::Dyn;
static S_DECLARED_RESULTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("pipelineId", wire::Schema::Str16),
    ("fromStepId", wire::Schema::Str16),
    ("resultKey", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("tone", wire::Schema::Str16),
    ("target", wire::Schema::Str16),
    ("position", wire::Schema::Num),
    ("traversalLimit", wire::Schema::OptJs(&wire::Schema::Num)),
]));

/// `declaredResults` over the binary wire.
#[wasm_bindgen(js_name = "routing_rs__declaredResultsWire")]
pub fn declared_results_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step_id: Value = wire::read_value(r, &S_DECLARED_RESULTS_0)?;
        let routes: Value = wire::read_value(r, &S_DECLARED_RESULTS_1)?;
        let out = &port::declared_results(step_id, routes)?;
        wire::write_value(w, out, &S_DECLARED_RESULTS_OUT)?;
        Ok(())
    })
}

static S_RESULT_UNLESS_UNCHANGED_SINCE_APPROVAL_0: wire::Schema = wire::Schema::Dyn;
static S_RESULT_UNLESS_UNCHANGED_SINCE_APPROVAL_OUT: wire::Schema = wire::Schema::Str16;

/// `resultUnlessUnchangedSinceApproval` over the binary wire.
#[wasm_bindgen(js_name = "routing_rs__resultUnlessUnchangedSinceApprovalWire")]
pub fn result_unless_unchanged_since_approval_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_RESULT_UNLESS_UNCHANGED_SINCE_APPROVAL_0)?;
        let out = &port::result_unless_unchanged_since_approval(input)?;
        wire::write_value(w, out, &S_RESULT_UNLESS_UNCHANGED_SINCE_APPROVAL_OUT)?;
        Ok(())
    })
}
