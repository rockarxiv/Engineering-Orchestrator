//! JS bindings for `packages/core/src/mcpConnect.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `claudeCodeAddArgs`.
fn claude_code_add_args_inner(url: String) -> Result<Vec<String>, String> {
    let out = port::claude_code_add_args(url)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "claudeCodeAddArgs")]
pub fn claude_code_add_args(url: String) -> Result<Vec<String>, JsError> {
    claude_code_add_args_inner(url).map_err(|e| JsError::new(&e))
}

/// `codexAddArgs`.
fn codex_add_args_inner(url: String) -> Result<Vec<String>, String> {
    let out = port::codex_add_args(url)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "codexAddArgs")]
pub fn codex_add_args(url: String) -> Result<Vec<String>, JsError> {
    codex_add_args_inner(url).map_err(|e| JsError::new(&e))
}

/// `mcpRemoteArgs`.
fn mcp_remote_args_inner(url: String) -> Result<Vec<String>, String> {
    let out = port::mcp_remote_args(url)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "mcpRemoteArgs")]
pub fn mcp_remote_args(url: String) -> Result<Vec<String>, JsError> {
    mcp_remote_args_inner(url).map_err(|e| JsError::new(&e))
}

/// `mcpRemoteEnv`.
fn mcp_remote_env_inner(token: String) -> Result<String, String> {
    let out = port::mcp_remote_env(token)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "mcpRemoteEnv")]
pub fn mcp_remote_env(token: String) -> Result<String, JsError> {
    mcp_remote_env_inner(token).map_err(|e| JsError::new(&e))
}

/// `shellQuote`.
fn shell_quote_inner(argument: String) -> Result<String, String> {
    let out = port::shell_quote(argument)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "shellQuote")]
pub fn shell_quote(argument: String) -> Result<String, JsError> {
    shell_quote_inner(argument).map_err(|e| JsError::new(&e))
}

/// `shellCommand`.
fn shell_command_inner(cli: String, args: Vec<String>) -> Result<String, String> {
    let out = port::shell_command(cli, args)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "shellCommand")]
pub fn shell_command(cli: String, args: Vec<String>) -> Result<String, JsError> {
    shell_command_inner(cli, args).map_err(|e| JsError::new(&e))
}

/// `mcpConnectCommand`.
fn mcp_connect_command_inner(client: String, url: String, token: String) -> Result<String, String> {
    let out = port::mcp_connect_command(client, url, token)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "mcpConnectCommand")]
pub fn mcp_connect_command(client: String, url: String, token: String) -> Result<String, JsError> {
    mcp_connect_command_inner(client, url, token).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "rustAnythingWireOut")]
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

static S_MCP_REMOTE_ENV_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Str16);

/// `mcpRemoteEnv` over the binary wire.
#[wasm_bindgen(js_name = "mcpRemoteEnvWire")]
pub fn mcp_remote_env_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let token: String = r.string16()?;
        let out = &port::mcp_remote_env(token)?;
        wire::write_value(w, out, &S_MCP_REMOTE_ENV_OUT)?;
        Ok(())
    })
}
