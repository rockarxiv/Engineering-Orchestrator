//! `packages/core/src/schemas/workspaces.ts`: the bindings of rust/core-schemas-workspaces-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-workspaces-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_workspaces_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `isAbsoluteHostPath`.
fn is_absolute_host_path_inner(path: String) -> Result<bool, String> {
    let out = port::is_absolute_host_path(path)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__isAbsoluteHostPath")]
pub fn is_absolute_host_path(path: String) -> Result<bool, JsError> {
    is_absolute_host_path_inner(path).map_err(|e| JsError::new(&e))
}

/// `normaliseReviewers`.
fn normalise_reviewers_inner(entries: String) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let out = port::normalise_reviewers(entries)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__normaliseReviewers")]
pub fn normalise_reviewers(entries: String) -> Result<String, JsError> {
    normalise_reviewers_inner(entries).map_err(|e| JsError::new(&e))
}

/// `stepWorkspaceChoice`.
fn step_workspace_choice_inner(workspace_id: String) -> Result<String, String> {
    let workspace_id = crate::js::from_json(&workspace_id)?;
    let out = port::step_workspace_choice(workspace_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__stepWorkspaceChoice")]
pub fn step_workspace_choice(workspace_id: String) -> Result<String, JsError> {
    step_workspace_choice_inner(workspace_id).map_err(|e| JsError::new(&e))
}

/// `parseWorkspaceConfig`.
fn parse_workspace_config_inner(kind: String, raw: String) -> Result<String, String> {
    let raw = crate::js::from_json(&raw)?;
    let out = port::parse_workspace_config(kind, raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__parseWorkspaceConfig")]
pub fn parse_workspace_config(kind: String, raw: String) -> Result<String, JsError> {
    parse_workspace_config_inner(kind, raw).map_err(|e| JsError::new(&e))
}

/// `declaredOutputs`.
fn declared_outputs_inner(inputs: String) -> Result<String, String> {
    let inputs = crate::js::from_json(&inputs)?;
    let out = port::declared_outputs(inputs)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__declaredOutputs")]
pub fn declared_outputs(inputs: String) -> Result<String, JsError> {
    declared_outputs_inner(inputs).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__rustAnythingWireOut")]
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

static S_NORMALISE_REVIEWERS_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALISE_REVIEWERS_OUT: wire::Schema = wire::Schema::Dyn;

/// `normaliseReviewers` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__normaliseReviewersWire")]
pub fn normalise_reviewers_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_NORMALISE_REVIEWERS_0)?;
        let out = &port::normalise_reviewers(entries)?;
        wire::write_value(w, out, &S_NORMALISE_REVIEWERS_OUT)?;
        Ok(())
    })
}

static S_STEP_WORKSPACE_CHOICE_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_WORKSPACE_CHOICE_OUT: wire::Schema = wire::Schema::Dyn;

/// `stepWorkspaceChoice` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__stepWorkspaceChoiceWire")]
pub fn step_workspace_choice_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let workspace_id: Value = wire::read_value(r, &S_STEP_WORKSPACE_CHOICE_0)?;
        let out = &port::step_workspace_choice(workspace_id)?;
        wire::write_value(w, out, &S_STEP_WORKSPACE_CHOICE_OUT)?;
        Ok(())
    })
}

static S_PARSE_WORKSPACE_CONFIG_1: wire::Schema = wire::Schema::Dyn;
static S_PARSE_WORKSPACE_CONFIG_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseWorkspaceConfig` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__parseWorkspaceConfigWire")]
pub fn parse_workspace_config_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let kind: String = r.string16()?;
        let raw: Value = wire::read_value(r, &S_PARSE_WORKSPACE_CONFIG_1)?;
        let out = &port::parse_workspace_config(kind, raw)?;
        wire::write_value(w, out, &S_PARSE_WORKSPACE_CONFIG_OUT)?;
        Ok(())
    })
}

static S_DECLARED_OUTPUTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `declaredOutputs` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_workspaces_rs__declaredOutputsWire")]
pub fn declared_outputs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let inputs: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::declared_outputs(inputs)?;
        wire::write_value(w, out, &S_DECLARED_OUTPUTS_OUT)?;
        Ok(())
    })
}
