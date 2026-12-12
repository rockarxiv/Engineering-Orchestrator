//! `packages/core/src/agent-capabilities.ts`: the bindings of rust/core-agent-capabilities-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-agent-capabilities-rs/src/port.rs"]
pub mod port;
#[path = "core_agent_capabilities_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `allowedToolsOf`.
fn allowed_tools_of_inner(config: String) -> Result<String, String> {
    let config = crate::js::from_json(&config)?;
    let out = port::allowed_tools_of(config)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__allowedToolsOf")]
pub fn allowed_tools_of(config: String) -> Result<String, JsError> {
    allowed_tools_of_inner(config).map_err(|e| JsError::new(&e))
}

/// `eoToolName`.
fn eo_tool_name_inner(name: String) -> Result<String, String> {
    let out = port::eo_tool_name(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__eoToolName")]
pub fn eo_tool_name(name: String) -> Result<String, JsError> {
    eo_tool_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `grantsTool`.
fn grants_tool_inner(config: String, names: String) -> Result<bool, String> {
    let config = crate::js::from_json(&config)?;
    let names = crate::js::from_json(&names)?;
    let out = port::grants_tool(config, names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__grantsTool")]
pub fn grants_tool(config: String, names: String) -> Result<bool, JsError> {
    grants_tool_inner(config, names).map_err(|e| JsError::new(&e))
}

/// `fullThreadEnabled`.
fn full_thread_enabled_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::full_thread_enabled(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__fullThreadEnabled")]
pub fn full_thread_enabled(agent: String) -> Result<bool, JsError> {
    full_thread_enabled_inner(agent).map_err(|e| JsError::new(&e))
}

/// `commentToolEnabled`.
fn comment_tool_enabled_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::comment_tool_enabled(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__commentToolEnabled")]
pub fn comment_tool_enabled(agent: String) -> Result<bool, JsError> {
    comment_tool_enabled_inner(agent).map_err(|e| JsError::new(&e))
}

/// `memoryNoteEnabled`.
fn memory_note_enabled_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::memory_note_enabled(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__memoryNoteEnabled")]
pub fn memory_note_enabled(agent: String) -> Result<bool, JsError> {
    memory_note_enabled_inner(agent).map_err(|e| JsError::new(&e))
}

/// `withMemoryNoteGrant`.
fn with_memory_note_grant_inner(config: String) -> Result<String, String> {
    let config = crate::js::from_json(&config)?;
    let out = port::with_memory_note_grant(config)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__withMemoryNoteGrant")]
pub fn with_memory_note_grant(config: String) -> Result<String, JsError> {
    with_memory_note_grant_inner(config).map_err(|e| JsError::new(&e))
}

/// `configToolsEnabled`.
fn config_tools_enabled_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::config_tools_enabled(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__configToolsEnabled")]
pub fn config_tools_enabled(agent: String) -> Result<bool, JsError> {
    config_tools_enabled_inner(agent).map_err(|e| JsError::new(&e))
}

/// `mcpToolId`.
fn mcp_tool_id_inner(name: String, known_servers: String) -> Result<String, String> {
    let known_servers = crate::js::from_json(&known_servers)?;
    let out = port::mcp_tool_id(name, known_servers)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__mcpToolId")]
pub fn mcp_tool_id(name: String, known_servers: String) -> Result<String, JsError> {
    mcp_tool_id_inner(name, known_servers).map_err(|e| JsError::new(&e))
}

/// `adminToolsEnabled`.
fn admin_tools_enabled_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::admin_tools_enabled(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__adminToolsEnabled")]
pub fn admin_tools_enabled(agent: String) -> Result<bool, JsError> {
    admin_tools_enabled_inner(agent).map_err(|e| JsError::new(&e))
}

/// `namesAdminServer`.
fn names_admin_server_inner(allowed: Vec<String>) -> Result<bool, String> {
    let out = port::names_admin_server(allowed)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__namesAdminServer")]
pub fn names_admin_server(allowed: Vec<String>) -> Result<bool, JsError> {
    names_admin_server_inner(allowed).map_err(|e| JsError::new(&e))
}

/// `mcpServersNamedIn`.
fn mcp_servers_named_in_inner(
    allowed: Vec<String>,
    known_servers: String,
) -> Result<Vec<String>, String> {
    let known_servers = crate::js::from_json(&known_servers)?;
    let out = port::mcp_servers_named_in(allowed, known_servers)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_agent_capabilities_rs__mcpServersNamedIn")]
pub fn mcp_servers_named_in(
    allowed: Vec<String>,
    known_servers: String,
) -> Result<Vec<String>, JsError> {
    mcp_servers_named_in_inner(allowed, known_servers).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__rustAnythingWireOut")]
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

static S_ALLOWED_TOOLS_OF_0: wire::Schema = wire::Schema::Dyn;
static S_ALLOWED_TOOLS_OF_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16));

/// `allowedToolsOf` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__allowedToolsOfWire")]
pub fn allowed_tools_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let config: Value = wire::read_value(r, &S_ALLOWED_TOOLS_OF_0)?;
        let out = &port::allowed_tools_of(config)?;
        wire::write_value(w, out, &S_ALLOWED_TOOLS_OF_OUT)?;
        Ok(())
    })
}

static S_FULL_THREAD_ENABLED_0: wire::Schema = wire::Schema::Dyn;

/// `fullThreadEnabled` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__fullThreadEnabledWire")]
pub fn full_thread_enabled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_FULL_THREAD_ENABLED_0)?;
        let out = &port::full_thread_enabled(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_COMMENT_TOOL_ENABLED_0: wire::Schema = wire::Schema::Dyn;

/// `commentToolEnabled` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__commentToolEnabledWire")]
pub fn comment_tool_enabled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_COMMENT_TOOL_ENABLED_0)?;
        let out = &port::comment_tool_enabled(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MEMORY_NOTE_ENABLED_0: wire::Schema = wire::Schema::Dyn;

/// `memoryNoteEnabled` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__memoryNoteEnabledWire")]
pub fn memory_note_enabled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_MEMORY_NOTE_ENABLED_0)?;
        let out = &port::memory_note_enabled(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_WITH_MEMORY_NOTE_GRANT_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_MEMORY_NOTE_GRANT_OUT: wire::Schema = wire::Schema::Dyn;

/// `withMemoryNoteGrant` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__withMemoryNoteGrantWire")]
pub fn with_memory_note_grant_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let config: Value = wire::read_value(r, &S_WITH_MEMORY_NOTE_GRANT_0)?;
        let out = &port::with_memory_note_grant(config)?;
        wire::write_value(w, out, &S_WITH_MEMORY_NOTE_GRANT_OUT)?;
        Ok(())
    })
}

static S_CONFIG_TOOLS_ENABLED_0: wire::Schema = wire::Schema::Dyn;

/// `configToolsEnabled` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__configToolsEnabledWire")]
pub fn config_tools_enabled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_CONFIG_TOOLS_ENABLED_0)?;
        let out = &port::config_tools_enabled(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MCP_TOOL_ID_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("server", wire::Schema::Str16),
    ("tool", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `mcpToolId` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__mcpToolIdWire")]
pub fn mcp_tool_id_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let known_servers: Option<Vec<String>> = r.opt_js(|r| r.list(|r| r.string16()))?;
        let out = &port::mcp_tool_id(name, known_servers)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_MCP_TOOL_ID_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_ADMIN_TOOLS_ENABLED_0: wire::Schema = wire::Schema::Dyn;

/// `adminToolsEnabled` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__adminToolsEnabledWire")]
pub fn admin_tools_enabled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_ADMIN_TOOLS_ENABLED_0)?;
        let out = &port::admin_tools_enabled(agent)?;
        w.bool(*out);
        Ok(())
    })
}

/// `mcpServersNamedIn` over the binary wire.
#[wasm_bindgen(js_name = "core_agent_capabilities_rs__mcpServersNamedInWire")]
pub fn mcp_servers_named_in_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let allowed: Vec<String> = r.list(|r| r.string16())?;
        let known_servers: Option<Vec<String>> = r.opt_js(|r| r.list(|r| r.string16()))?;
        let out = &port::mcp_servers_named_in(allowed, known_servers)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}
