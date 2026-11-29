//! `packages/core/src/schemas/mcpServers.ts`: the bindings of rust/core-schemas-mcpservers-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-mcpservers-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_mcpservers_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `reservedMcpServerName`.
fn reserved_mcp_server_name_inner(name: String) -> Result<String, String> {
    let out = port::reserved_mcp_server_name(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__reservedMcpServerName")]
pub fn reserved_mcp_server_name(name: String) -> Result<String, JsError> {
    reserved_mcp_server_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `isDeliverableMcpServer`.
fn is_deliverable_mcp_server_inner(server: String) -> Result<String, String> {
    let server = crate::js::from_json(&server)?;
    let out = port::is_deliverable_mcp_server(server)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__isDeliverableMcpServer")]
pub fn is_deliverable_mcp_server(server: String) -> Result<String, JsError> {
    is_deliverable_mcp_server_inner(server).map_err(|e| JsError::new(&e))
}

/// `readMcpServerDraft`.
fn read_mcp_server_draft_inner(draft: String) -> Result<String, String> {
    let draft = crate::js::from_json(&draft)?;
    let out = port::read_mcp_server_draft(draft)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__readMcpServerDraft")]
pub fn read_mcp_server_draft(draft: String) -> Result<String, JsError> {
    read_mcp_server_draft_inner(draft).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__rustAnythingWireOut")]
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

static S_RESERVED_MCP_SERVER_NAME_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `reservedMcpServerName` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__reservedMcpServerNameWire")]
pub fn reserved_mcp_server_name_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::reserved_mcp_server_name(name)?;
        wire::write_value(w, out, &S_RESERVED_MCP_SERVER_NAME_OUT)?;
        Ok(())
    })
}

static S_IS_DELIVERABLE_MCP_SERVER_0: wire::Schema = wire::Schema::Dyn;
static S_IS_DELIVERABLE_MCP_SERVER_OUT: wire::Schema = wire::Schema::Bool;

/// `isDeliverableMcpServer` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__isDeliverableMcpServerWire")]
pub fn is_deliverable_mcp_server_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let server: Value = wire::read_value(r, &S_IS_DELIVERABLE_MCP_SERVER_0)?;
        let out = &port::is_deliverable_mcp_server(server)?;
        wire::write_value(w, out, &S_IS_DELIVERABLE_MCP_SERVER_OUT)?;
        Ok(())
    })
}

static S_READ_MCP_SERVER_DRAFT_0: wire::Schema = wire::Schema::Dyn;
static S_READ_MCP_SERVER_DRAFT_OUT: wire::Schema = wire::Schema::Dyn;

/// `readMcpServerDraft` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_mcpservers_rs__readMcpServerDraftWire")]
pub fn read_mcp_server_draft_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let draft: Value = wire::read_value(r, &S_READ_MCP_SERVER_DRAFT_0)?;
        let out = &port::read_mcp_server_draft(draft)?;
        wire::write_value(w, out, &S_READ_MCP_SERVER_DRAFT_OUT)?;
        Ok(())
    })
}
