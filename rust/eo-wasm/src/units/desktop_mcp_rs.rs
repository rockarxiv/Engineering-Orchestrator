//! `apps/desktop/src/main/mcp/`: the bindings of rust/desktop-mcp-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-mcp-rs/src/port.rs"]
pub mod port;
#[path = "desktop_mcp_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `agentMcpStdioConfig`.
fn agent_mcp_stdio_config_inner(server: String) -> Result<String, String> {
    let server = crate::js::from_json(&server)?;
    let out = port::agent_mcp_stdio_config(server)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcp_rs__agentMcpStdioConfig")]
pub fn agent_mcp_stdio_config(server: String) -> Result<String, JsError> {
    agent_mcp_stdio_config_inner(server).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_mcp_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_mcp_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_mcp_rs__rustAnythingWireOut")]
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

static S_AGENT_MCP_STDIO_CONFIG_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_MCP_STDIO_CONFIG_OUT: wire::Schema = wire::Schema::Obj(&[
    ("command", wire::Schema::Str16),
    ("args", wire::Schema::List(&wire::Schema::Str16)),
    (
        "env",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Str16)),
    ),
]);

/// `agentMcpStdioConfig` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcp_rs__agentMcpStdioConfigWire")]
pub fn agent_mcp_stdio_config_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let server: Value = wire::read_value(r, &S_AGENT_MCP_STDIO_CONFIG_0)?;
        let out = &port::agent_mcp_stdio_config(server)?;
        wire::write_value(w, out, &S_AGENT_MCP_STDIO_CONFIG_OUT)?;
        Ok(())
    })
}
