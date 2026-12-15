//! `packages/core/src/schemas/connectors.ts`: the bindings of rust/core-schemas-connectors-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-connectors-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_connectors_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `connectorConnected`.
fn connector_connected_inner(setup: String, secrets_set: String) -> Result<bool, String> {
    let setup = crate::js::from_json(&setup)?;
    let secrets_set = crate::js::from_json(&secrets_set)?;
    let out = port::connector_connected(setup, secrets_set)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorConnected")]
pub fn connector_connected(setup: String, secrets_set: String) -> Result<bool, JsError> {
    connector_connected_inner(setup, secrets_set).map_err(|e| JsError::new(&e))
}

/// `connectorProblem`.
fn connector_problem_inner(setup: String, secrets_set: String) -> Result<String, String> {
    let setup = crate::js::from_json(&setup)?;
    let secrets_set = crate::js::from_json(&secrets_set)?;
    let out = port::connector_problem(setup, secrets_set)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorProblem")]
pub fn connector_problem(setup: String, secrets_set: String) -> Result<String, JsError> {
    connector_problem_inner(setup, secrets_set).map_err(|e| JsError::new(&e))
}

/// `connectorSetupProblems`.
fn connector_setup_problems_inner(setup: String) -> Result<Vec<String>, String> {
    let setup = crate::js::from_json(&setup)?;
    let out = port::connector_setup_problems(setup)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorSetupProblems")]
pub fn connector_setup_problems(setup: String) -> Result<Vec<String>, JsError> {
    connector_setup_problems_inner(setup).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__rustAnythingWireOut")]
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

static S_CONNECTOR_CONNECTED_0: wire::Schema = wire::Schema::Dyn;
static S_CONNECTOR_CONNECTED_1: wire::Schema = wire::Schema::Dyn;

/// `connectorConnected` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorConnectedWire")]
pub fn connector_connected_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let setup: Value = wire::read_value(r, &S_CONNECTOR_CONNECTED_0)?;
        let secrets_set: Value = wire::read_value(r, &S_CONNECTOR_CONNECTED_1)?;
        let out = &port::connector_connected(setup, secrets_set)?;
        w.bool(*out);
        Ok(())
    })
}

static S_CONNECTOR_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_CONNECTOR_PROBLEM_1: wire::Schema = wire::Schema::Dyn;
static S_CONNECTOR_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `connectorProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorProblemWire")]
pub fn connector_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let setup: Value = wire::read_value(r, &S_CONNECTOR_PROBLEM_0)?;
        let secrets_set: Value = wire::read_value(r, &S_CONNECTOR_PROBLEM_1)?;
        let out = &port::connector_problem(setup, secrets_set)?;
        wire::write_value(w, out, &S_CONNECTOR_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_CONNECTOR_SETUP_PROBLEMS_0: wire::Schema = wire::Schema::Dyn;

/// `connectorSetupProblems` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_connectors_rs__connectorSetupProblemsWire")]
pub fn connector_setup_problems_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let setup: Value = wire::read_value(r, &S_CONNECTOR_SETUP_PROBLEMS_0)?;
        let out = &port::connector_setup_problems(setup)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}
