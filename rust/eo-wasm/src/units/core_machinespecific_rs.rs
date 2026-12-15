//! `packages/core/src/machineSpecific.ts`: the bindings of rust/core-machinespecific-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-machinespecific-rs/src/port.rs"]
pub mod port;
#[path = "core_machinespecific_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `machineSpecificValues`.
fn machine_specific_values_inner(text: String) -> Result<String, String> {
    let out = port::machine_specific_values(text)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__machineSpecificValues")]
pub fn machine_specific_values(text: String) -> Result<String, JsError> {
    machine_specific_values_inner(text).map_err(|e| JsError::new(&e))
}

/// `codeMachineSpecificWarnings`.
fn code_machine_specific_warnings_inner(code: String) -> Result<String, String> {
    let out = port::code_machine_specific_warnings(code)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__codeMachineSpecificWarnings")]
pub fn code_machine_specific_warnings(code: String) -> Result<String, JsError> {
    code_machine_specific_warnings_inner(code).map_err(|e| JsError::new(&e))
}

/// `manifestMachineSpecificWarnings`.
fn manifest_machine_specific_warnings_inner(manifest: String) -> Result<String, String> {
    let manifest = crate::js::from_json(&manifest)?;
    let out = port::manifest_machine_specific_warnings(manifest)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__manifestMachineSpecificWarnings")]
pub fn manifest_machine_specific_warnings(manifest: String) -> Result<String, JsError> {
    manifest_machine_specific_warnings_inner(manifest).map_err(|e| JsError::new(&e))
}

/// `testCaseMachineSpecificWarnings`.
fn test_case_machine_specific_warnings_inner(test: String) -> Result<String, String> {
    let test = crate::js::from_json(&test)?;
    let out = port::test_case_machine_specific_warnings(test)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__testCaseMachineSpecificWarnings")]
pub fn test_case_machine_specific_warnings(test: String) -> Result<String, JsError> {
    test_case_machine_specific_warnings_inner(test).map_err(|e| JsError::new(&e))
}

/// `moduleMachineSpecificWarnings`.
fn module_machine_specific_warnings_inner(module: String) -> Result<String, String> {
    let module = crate::js::from_json(&module)?;
    let out = port::module_machine_specific_warnings(module)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__moduleMachineSpecificWarnings")]
pub fn module_machine_specific_warnings(module: String) -> Result<String, JsError> {
    module_machine_specific_warnings_inner(module).map_err(|e| JsError::new(&e))
}

/// `pipelineStepMachineSpecificWarnings`.
fn pipeline_step_machine_specific_warnings_inner(step: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let out = port::pipeline_step_machine_specific_warnings(step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__pipelineStepMachineSpecificWarnings")]
pub fn pipeline_step_machine_specific_warnings(step: String) -> Result<String, JsError> {
    pipeline_step_machine_specific_warnings_inner(step).map_err(|e| JsError::new(&e))
}

/// `pipelineMachineSpecificWarnings`.
fn pipeline_machine_specific_warnings_inner(steps: String) -> Result<String, String> {
    let steps = crate::js::from_json(&steps)?;
    let out = port::pipeline_machine_specific_warnings(steps)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__pipelineMachineSpecificWarnings")]
pub fn pipeline_machine_specific_warnings(steps: String) -> Result<String, JsError> {
    pipeline_machine_specific_warnings_inner(steps).map_err(|e| JsError::new(&e))
}

/// `instructionsMachineSpecificWarnings`.
fn instructions_machine_specific_warnings_inner(
    instructions: String,
    shipped: String,
) -> Result<String, String> {
    let shipped = crate::js::from_json(&shipped)?;
    let out = port::instructions_machine_specific_warnings(instructions, shipped)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__instructionsMachineSpecificWarnings")]
pub fn instructions_machine_specific_warnings(
    instructions: String,
    shipped: String,
) -> Result<String, JsError> {
    instructions_machine_specific_warnings_inner(instructions, shipped)
        .map_err(|e| JsError::new(&e))
}

/// `skillMachineSpecificWarnings`.
fn skill_machine_specific_warnings_inner(body: String) -> Result<String, String> {
    let out = port::skill_machine_specific_warnings(body)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__skillMachineSpecificWarnings")]
pub fn skill_machine_specific_warnings(body: String) -> Result<String, JsError> {
    skill_machine_specific_warnings_inner(body).map_err(|e| JsError::new(&e))
}

/// `describeMachineSpecificPlace`.
fn describe_machine_specific_place_inner(r#where: String) -> Result<String, String> {
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::describe_machine_specific_place(r#where)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__describeMachineSpecificPlace")]
pub fn describe_machine_specific_place(r#where: String) -> Result<String, JsError> {
    describe_machine_specific_place_inner(r#where).map_err(|e| JsError::new(&e))
}

/// `describeMachineSpecificWarning`.
fn describe_machine_specific_warning_inner(warning: String) -> Result<String, String> {
    let warning = crate::js::from_json(&warning)?;
    let out = port::describe_machine_specific_warning(warning)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_machinespecific_rs__describeMachineSpecificWarning")]
pub fn describe_machine_specific_warning(warning: String) -> Result<String, JsError> {
    describe_machine_specific_warning_inner(warning).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_machinespecific_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_machinespecific_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_machinespecific_rs__rustAnythingWireOut")]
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

static S_MACHINE_SPECIFIC_VALUES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("line", wire::Schema::Num),
    ("text", wire::Schema::Str16),
    ("kind", wire::Schema::Dyn),
]));

/// `machineSpecificValues` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__machineSpecificValuesWire")]
pub fn machine_specific_values_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let out = &port::machine_specific_values(text)?;
        wire::write_value(w, out, &S_MACHINE_SPECIFIC_VALUES_OUT)?;
        Ok(())
    })
}

static S_CODE_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `codeMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__codeMachineSpecificWarningsWire")]
pub fn code_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let code: String = r.string16()?;
        let out = &port::code_machine_specific_warnings(code)?;
        wire::write_value(w, out, &S_CODE_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_MANIFEST_MACHINE_SPECIFIC_WARNINGS_0: wire::Schema = wire::Schema::Dyn;
static S_MANIFEST_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `manifestMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__manifestMachineSpecificWarningsWire")]
pub fn manifest_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let manifest: Value = wire::read_value(r, &S_MANIFEST_MACHINE_SPECIFIC_WARNINGS_0)?;
        let out = &port::manifest_machine_specific_warnings(manifest)?;
        wire::write_value(w, out, &S_MANIFEST_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_TEST_CASE_MACHINE_SPECIFIC_WARNINGS_0: wire::Schema = wire::Schema::Dyn;
static S_TEST_CASE_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `testCaseMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__testCaseMachineSpecificWarningsWire")]
pub fn test_case_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let test: Value = wire::read_value(r, &S_TEST_CASE_MACHINE_SPECIFIC_WARNINGS_0)?;
        let out = &port::test_case_machine_specific_warnings(test)?;
        wire::write_value(w, out, &S_TEST_CASE_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_MODULE_MACHINE_SPECIFIC_WARNINGS_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `moduleMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__moduleMachineSpecificWarningsWire")]
pub fn module_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let module: Value = wire::read_value(r, &S_MODULE_MACHINE_SPECIFIC_WARNINGS_0)?;
        let out = &port::module_machine_specific_warnings(module)?;
        wire::write_value(w, out, &S_MODULE_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_PIPELINE_STEP_MACHINE_SPECIFIC_WARNINGS_0: wire::Schema = wire::Schema::Dyn;
static S_PIPELINE_STEP_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `pipelineStepMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__pipelineStepMachineSpecificWarningsWire")]
pub fn pipeline_step_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Value = wire::read_value(r, &S_PIPELINE_STEP_MACHINE_SPECIFIC_WARNINGS_0)?;
        let out = &port::pipeline_step_machine_specific_warnings(step)?;
        wire::write_value(w, out, &S_PIPELINE_STEP_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_PIPELINE_MACHINE_SPECIFIC_WARNINGS_0: wire::Schema = wire::Schema::Dyn;
static S_PIPELINE_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `pipelineMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__pipelineMachineSpecificWarningsWire")]
pub fn pipeline_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let steps: Value = wire::read_value(r, &S_PIPELINE_MACHINE_SPECIFIC_WARNINGS_0)?;
        let out = &port::pipeline_machine_specific_warnings(steps)?;
        wire::write_value(w, out, &S_PIPELINE_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_INSTRUCTIONS_MACHINE_SPECIFIC_WARNINGS_1: wire::Schema = wire::Schema::Dyn;
static S_INSTRUCTIONS_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Dyn);

/// `instructionsMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__instructionsMachineSpecificWarningsWire")]
pub fn instructions_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let instructions: String = r.string16()?;
        let shipped: Value = wire::read_value(r, &S_INSTRUCTIONS_MACHINE_SPECIFIC_WARNINGS_1)?;
        let out = &port::instructions_machine_specific_warnings(instructions, shipped)?;
        wire::write_value(w, out, &S_INSTRUCTIONS_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_SKILL_MACHINE_SPECIFIC_WARNINGS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `skillMachineSpecificWarnings` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__skillMachineSpecificWarningsWire")]
pub fn skill_machine_specific_warnings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let body: String = r.string16()?;
        let out = &port::skill_machine_specific_warnings(body)?;
        wire::write_value(w, out, &S_SKILL_MACHINE_SPECIFIC_WARNINGS_OUT)?;
        Ok(())
    })
}

static S_DESCRIBE_MACHINE_SPECIFIC_PLACE_0: wire::Schema = wire::Schema::Dyn;
static S_DESCRIBE_MACHINE_SPECIFIC_PLACE_OUT: wire::Schema = wire::Schema::Str16;

/// `describeMachineSpecificPlace` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__describeMachineSpecificPlaceWire")]
pub fn describe_machine_specific_place_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#where: Value = wire::read_value(r, &S_DESCRIBE_MACHINE_SPECIFIC_PLACE_0)?;
        let out = &port::describe_machine_specific_place(r#where)?;
        wire::write_value(w, out, &S_DESCRIBE_MACHINE_SPECIFIC_PLACE_OUT)?;
        Ok(())
    })
}

static S_DESCRIBE_MACHINE_SPECIFIC_WARNING_0: wire::Schema = wire::Schema::Dyn;

/// `describeMachineSpecificWarning` over the binary wire.
#[wasm_bindgen(js_name = "core_machinespecific_rs__describeMachineSpecificWarningWire")]
pub fn describe_machine_specific_warning_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let warning: Value = wire::read_value(r, &S_DESCRIBE_MACHINE_SPECIFIC_WARNING_0)?;
        let out = &port::describe_machine_specific_warning(warning)?;
        w.string16(out);
        Ok(())
    })
}
