//! `apps/desktop/src/main/roles/pipelineRead.ts`: the bindings of rust/desktop-roles-pipelineread-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-roles-pipelineread-rs/src/port.rs"]
pub mod port;
#[path = "desktop_roles_pipelineread_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `pipelineReadToolOf`.
fn pipeline_read_tool_of_inner(name: String) -> Result<String, String> {
    let out = port::pipeline_read_tool_of(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__pipelineReadToolOf")]
pub fn pipeline_read_tool_of(name: String) -> Result<String, JsError> {
    pipeline_read_tool_of_inner(name).map_err(|e| JsError::new(&e))
}

/// `adminToolOf`.
fn admin_tool_of_inner(name: String) -> Result<String, String> {
    let out = port::admin_tool_of(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__adminToolOf")]
pub fn admin_tool_of(name: String) -> Result<String, JsError> {
    admin_tool_of_inner(name).map_err(|e| JsError::new(&e))
}

/// `pipelineReadVerdict`.
fn pipeline_read_verdict_inner(events: String, pipeline_id: String) -> Result<String, String> {
    let events = crate::js::from_json(&events)?;
    let out = port::pipeline_read_verdict(events, pipeline_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__pipelineReadVerdict")]
pub fn pipeline_read_verdict(events: String, pipeline_id: String) -> Result<String, JsError> {
    pipeline_read_verdict_inner(events, pipeline_id).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__rustAnythingWireOut")]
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

/// `pipelineReadToolOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__pipelineReadToolOfWire")]
pub fn pipeline_read_tool_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::pipeline_read_tool_of(name)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_ADMIN_TOOL_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `adminToolOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__adminToolOfWire")]
pub fn admin_tool_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::admin_tool_of(name)?;
        wire::write_value(w, out, &S_ADMIN_TOOL_OF_OUT)?;
        Ok(())
    })
}

static S_PIPELINE_READ_VERDICT_0: wire::Schema = wire::Schema::Dyn;
static S_PIPELINE_READ_VERDICT_OUT: wire::Schema = wire::Schema::Dyn;

/// `pipelineReadVerdict` over the binary wire.
#[wasm_bindgen(js_name = "desktop_roles_pipelineread_rs__pipelineReadVerdictWire")]
pub fn pipeline_read_verdict_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let events: Value = wire::read_value(r, &S_PIPELINE_READ_VERDICT_0)?;
        let pipeline_id: String = r.string16()?;
        let out = &port::pipeline_read_verdict(events, pipeline_id)?;
        wire::write_value(w, out, &S_PIPELINE_READ_VERDICT_OUT)?;
        Ok(())
    })
}
