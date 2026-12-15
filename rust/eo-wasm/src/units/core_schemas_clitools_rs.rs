//! `packages/core/src/schemas/cliTools.ts`: the bindings of rust/core-schemas-clitools-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-clitools-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_clitools_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `cliToolCommandProblem`.
fn cli_tool_command_problem_inner(command: String) -> Result<String, String> {
    let out = port::cli_tool_command_problem(command)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_clitools_rs__cliToolCommandProblem")]
pub fn cli_tool_command_problem(command: String) -> Result<String, JsError> {
    cli_tool_command_problem_inner(command).map_err(|e| JsError::new(&e))
}

/// `readCliToolDraft`.
fn read_cli_tool_draft_inner(draft: String) -> Result<String, String> {
    let draft = crate::js::from_json(&draft)?;
    let out = port::read_cli_tool_draft(draft)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_clitools_rs__readCliToolDraft")]
pub fn read_cli_tool_draft(draft: String) -> Result<String, JsError> {
    read_cli_tool_draft_inner(draft).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_clitools_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_clitools_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_clitools_rs__rustAnythingWireOut")]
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

static S_CLI_TOOL_COMMAND_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `cliToolCommandProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_clitools_rs__cliToolCommandProblemWire")]
pub fn cli_tool_command_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let command: String = r.string16()?;
        let out = &port::cli_tool_command_problem(command)?;
        wire::write_value(w, out, &S_CLI_TOOL_COMMAND_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_READ_CLI_TOOL_DRAFT_0: wire::Schema = wire::Schema::Dyn;
static S_READ_CLI_TOOL_DRAFT_OUT: wire::Schema = wire::Schema::Dyn;

/// `readCliToolDraft` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_clitools_rs__readCliToolDraftWire")]
pub fn read_cli_tool_draft_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let draft: Value = wire::read_value(r, &S_READ_CLI_TOOL_DRAFT_0)?;
        let out = &port::read_cli_tool_draft(draft)?;
        wire::write_value(w, out, &S_READ_CLI_TOOL_DRAFT_OUT)?;
        Ok(())
    })
}
