//! `packages/core/src/schemas/modules.ts`: the bindings of rust/core-schemas-modules-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-modules-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_modules_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `moduleTestShortfalls`.
fn module_test_shortfalls_inner(module: String) -> Result<String, String> {
    let module = crate::js::from_json(&module)?;
    let out = port::module_test_shortfalls(module)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_modules_rs__moduleTestShortfalls")]
pub fn module_test_shortfalls(module: String) -> Result<String, JsError> {
    module_test_shortfalls_inner(module).map_err(|e| JsError::new(&e))
}

/// `describeModuleTestShortfall`.
fn describe_module_test_shortfall_inner(shortfall: String) -> Result<String, String> {
    let shortfall = crate::js::from_json(&shortfall)?;
    let out = port::describe_module_test_shortfall(shortfall)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_modules_rs__describeModuleTestShortfall")]
pub fn describe_module_test_shortfall(shortfall: String) -> Result<String, JsError> {
    describe_module_test_shortfall_inner(shortfall).map_err(|e| JsError::new(&e))
}

/// `moduleInputProblems`.
fn module_input_problems_inner(manifest: String, configured: String) -> Result<String, String> {
    let manifest = crate::js::from_json(&manifest)?;
    let configured = crate::js::from_json(&configured)?;
    let out = port::module_input_problems(manifest, configured)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_modules_rs__moduleInputProblems")]
pub fn module_input_problems(manifest: String, configured: String) -> Result<String, JsError> {
    module_input_problems_inner(manifest, configured).map_err(|e| JsError::new(&e))
}

/// `declaredStepInputs`.
fn declared_step_inputs_inner(manifest: String, configured: String) -> Result<String, String> {
    let manifest = crate::js::from_json(&manifest)?;
    let configured = crate::js::from_json(&configured)?;
    let out = port::declared_step_inputs(manifest, configured)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_modules_rs__declaredStepInputs")]
pub fn declared_step_inputs(manifest: String, configured: String) -> Result<String, JsError> {
    declared_step_inputs_inner(manifest, configured).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__rustAnythingWireOut")]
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

static S_MODULE_TEST_SHORTFALLS_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_TEST_SHORTFALLS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `moduleTestShortfalls` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__moduleTestShortfallsWire")]
pub fn module_test_shortfalls_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let module: Value = wire::read_value(r, &S_MODULE_TEST_SHORTFALLS_0)?;
        let out = &port::module_test_shortfalls(module)?;
        wire::write_value(w, out, &S_MODULE_TEST_SHORTFALLS_OUT)?;
        Ok(())
    })
}

static S_DESCRIBE_MODULE_TEST_SHORTFALL_0: wire::Schema = wire::Schema::Dyn;
static S_DESCRIBE_MODULE_TEST_SHORTFALL_OUT: wire::Schema = wire::Schema::Str16;

/// `describeModuleTestShortfall` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__describeModuleTestShortfallWire")]
pub fn describe_module_test_shortfall_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shortfall: Value = wire::read_value(r, &S_DESCRIBE_MODULE_TEST_SHORTFALL_0)?;
        let out = &port::describe_module_test_shortfall(shortfall)?;
        wire::write_value(w, out, &S_DESCRIBE_MODULE_TEST_SHORTFALL_OUT)?;
        Ok(())
    })
}

static S_MODULE_INPUT_PROBLEMS_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_INPUT_PROBLEMS_1: wire::Schema = wire::Schema::Dyn;
static S_MODULE_INPUT_PROBLEMS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `moduleInputProblems` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__moduleInputProblemsWire")]
pub fn module_input_problems_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let manifest: Value = wire::read_value(r, &S_MODULE_INPUT_PROBLEMS_0)?;
        let configured: Value = wire::read_value(r, &S_MODULE_INPUT_PROBLEMS_1)?;
        let out = &port::module_input_problems(manifest, configured)?;
        wire::write_value(w, out, &S_MODULE_INPUT_PROBLEMS_OUT)?;
        Ok(())
    })
}

static S_DECLARED_STEP_INPUTS_0: wire::Schema = wire::Schema::Dyn;
static S_DECLARED_STEP_INPUTS_1: wire::Schema = wire::Schema::Dyn;
static S_DECLARED_STEP_INPUTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `declaredStepInputs` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_modules_rs__declaredStepInputsWire")]
pub fn declared_step_inputs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let manifest: Value = wire::read_value(r, &S_DECLARED_STEP_INPUTS_0)?;
        let configured: Value = wire::read_value(r, &S_DECLARED_STEP_INPUTS_1)?;
        let out = &port::declared_step_inputs(manifest, configured)?;
        wire::write_value(w, out, &S_DECLARED_STEP_INPUTS_OUT)?;
        Ok(())
    })
}
