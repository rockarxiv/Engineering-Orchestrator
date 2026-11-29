//! `packages/core/src/moduleReadiness.ts`: the bindings of rust/core-modulereadiness-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-modulereadiness-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-modulereadiness-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `moduleReadinessProblems`.
fn module_readiness_problems_inner(readiness: String) -> Result<String, String> {
    let readiness = crate::js::from_json(&readiness)?;
    let out = port::module_readiness_problems(readiness)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_modulereadiness_rs__moduleReadinessProblems")]
pub fn module_readiness_problems(readiness: String) -> Result<String, JsError> {
    module_readiness_problems_inner(readiness).map_err(|e| JsError::new(&e))
}

/// `moduleReadinessRefusal`.
fn module_readiness_refusal_inner(
    module_name: String,
    readiness: String,
) -> Result<String, String> {
    let readiness = crate::js::from_json(&readiness)?;
    let out = port::module_readiness_refusal(module_name, readiness)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_modulereadiness_rs__moduleReadinessRefusal")]
pub fn module_readiness_refusal(module_name: String, readiness: String) -> Result<String, JsError> {
    module_readiness_refusal_inner(module_name, readiness).map_err(|e| JsError::new(&e))
}

/// `unsetModuleEnvironment`.
fn unset_module_environment_inner(readiness: String) -> Result<String, String> {
    let readiness = crate::js::from_json(&readiness)?;
    let out = port::unset_module_environment(readiness)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_modulereadiness_rs__unsetModuleEnvironment")]
pub fn unset_module_environment(readiness: String) -> Result<String, JsError> {
    unset_module_environment_inner(readiness).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__rustAnythingWireOut")]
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

static S_MODULE_READINESS_PROBLEMS_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_READINESS_PROBLEMS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `moduleReadinessProblems` over the binary wire.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__moduleReadinessProblemsWire")]
pub fn module_readiness_problems_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let readiness: Value = wire::read_value(r, &S_MODULE_READINESS_PROBLEMS_0)?;
        let out = &port::module_readiness_problems(readiness)?;
        wire::write_value(w, out, &S_MODULE_READINESS_PROBLEMS_OUT)?;
        Ok(())
    })
}

static S_MODULE_READINESS_REFUSAL_1: wire::Schema = wire::Schema::Dyn;
static S_MODULE_READINESS_REFUSAL_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `moduleReadinessRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__moduleReadinessRefusalWire")]
pub fn module_readiness_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let module_name: String = r.string16()?;
        let readiness: Value = wire::read_value(r, &S_MODULE_READINESS_REFUSAL_1)?;
        let out = &port::module_readiness_refusal(module_name, readiness)?;
        wire::write_value(w, out, &S_MODULE_READINESS_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_UNSET_MODULE_ENVIRONMENT_0: wire::Schema = wire::Schema::Dyn;
static S_UNSET_MODULE_ENVIRONMENT_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `unsetModuleEnvironment` over the binary wire.
#[wasm_bindgen(js_name = "core_modulereadiness_rs__unsetModuleEnvironmentWire")]
pub fn unset_module_environment_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let readiness: Value = wire::read_value(r, &S_UNSET_MODULE_ENVIRONMENT_0)?;
        let out = &port::unset_module_environment(readiness)?;
        wire::write_value(w, out, &S_UNSET_MODULE_ENVIRONMENT_OUT)?;
        Ok(())
    })
}
