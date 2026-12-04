//! `packages/core/src/ipc.ts`: the bindings of rust/core-ipc-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-ipc-rs/src/port.rs"]
pub mod port;
#[path = "core_ipc_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `ipcRequestBytes`.
fn ipc_request_bytes_inner(payload: String) -> Result<f64, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::ipc_request_bytes(payload)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__ipcRequestBytes")]
pub fn ipc_request_bytes(payload: String) -> Result<f64, JsError> {
    ipc_request_bytes_inner(payload).map_err(|e| JsError::new(&e))
}

/// `isMachineChannel`.
fn is_machine_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_machine_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isMachineChannel")]
pub fn is_machine_channel(channel: String) -> Result<bool, JsError> {
    is_machine_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `machineOnlyRefusal`.
fn machine_only_refusal_inner(channel: String) -> Result<String, String> {
    let channel = crate::js::from_json(&channel)?;
    let out = port::machine_only_refusal(channel)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__machineOnlyRefusal")]
pub fn machine_only_refusal(channel: String) -> Result<String, JsError> {
    machine_only_refusal_inner(channel).map_err(|e| JsError::new(&e))
}

/// `sectionLockedRefusal`.
fn section_locked_refusal_inner(lock: String) -> Result<String, String> {
    let lock = crate::js::from_json(&lock)?;
    let out = port::section_locked_refusal(lock)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__sectionLockedRefusal")]
pub fn section_locked_refusal(lock: String) -> Result<String, JsError> {
    section_locked_refusal_inner(lock).map_err(|e| JsError::new(&e))
}

/// `isDesktopOnlyChannel`.
fn is_desktop_only_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_desktop_only_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isDesktopOnlyChannel")]
pub fn is_desktop_only_channel(channel: String) -> Result<bool, JsError> {
    is_desktop_only_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `notADesktopRefusal`.
fn not_a_desktop_refusal_inner(channel: String) -> Result<String, String> {
    let out = port::not_a_desktop_refusal(channel)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__notADesktopRefusal")]
pub fn not_a_desktop_refusal(channel: String) -> Result<String, JsError> {
    not_a_desktop_refusal_inner(channel).map_err(|e| JsError::new(&e))
}

/// `isDeviceScopedChannel`.
fn is_device_scoped_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_device_scoped_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isDeviceScopedChannel")]
pub fn is_device_scoped_channel(channel: String) -> Result<bool, JsError> {
    is_device_scoped_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `withDeviceIdentity`.
fn with_device_identity_inner(
    channel: String,
    payload: String,
    device_id: String,
) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::with_device_identity(channel, payload, device_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withDeviceIdentity")]
pub fn with_device_identity(
    channel: String,
    payload: String,
    device_id: String,
) -> Result<String, JsError> {
    with_device_identity_inner(channel, payload, device_id).map_err(|e| JsError::new(&e))
}

/// `isActorScopedChannel`.
fn is_actor_scoped_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_actor_scoped_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isActorScopedChannel")]
pub fn is_actor_scoped_channel(channel: String) -> Result<bool, JsError> {
    is_actor_scoped_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `withActingDevice`.
fn with_acting_device_inner(
    channel: String,
    payload: String,
    device_id: Option<String>,
) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::with_acting_device(channel, payload, device_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withActingDevice")]
pub fn with_acting_device(
    channel: String,
    payload: String,
    device_id: Option<String>,
) -> Result<String, JsError> {
    with_acting_device_inner(channel, payload, device_id).map_err(|e| JsError::new(&e))
}

/// `withMcpClient`.
fn with_mcp_client_inner(channel: String, payload: String) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::with_mcp_client(channel, payload)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withMcpClient")]
pub fn with_mcp_client(channel: String, payload: String) -> Result<String, JsError> {
    with_mcp_client_inner(channel, payload).map_err(|e| JsError::new(&e))
}

/// `isAgentActedChannel`.
fn is_agent_acted_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_agent_acted_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isAgentActedChannel")]
pub fn is_agent_acted_channel(channel: String) -> Result<bool, JsError> {
    is_agent_acted_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `withActingAgent`.
fn with_acting_agent_inner(
    channel: String,
    payload: String,
    agent_id: Option<String>,
) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::with_acting_agent(channel, payload, agent_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withActingAgent")]
pub fn with_acting_agent(
    channel: String,
    payload: String,
    agent_id: Option<String>,
) -> Result<String, JsError> {
    with_acting_agent_inner(channel, payload, agent_id).map_err(|e| JsError::new(&e))
}

/// `withPathsFrom`.
fn with_paths_from_inner(channel: String, payload: String, from: String) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let from = crate::js::from_json(&from)?;
    let out = port::with_paths_from(channel, payload, from)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withPathsFrom")]
pub fn with_paths_from(channel: String, payload: String, from: String) -> Result<String, JsError> {
    with_paths_from_inner(channel, payload, from).map_err(|e| JsError::new(&e))
}

/// `withoutWorkClaim`.
fn without_work_claim_inner(channel: String, payload: String) -> Result<String, String> {
    let payload = crate::js::from_json(&payload)?;
    let out = port::without_work_claim(channel, payload)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__withoutWorkClaim")]
pub fn without_work_claim(channel: String, payload: String) -> Result<String, JsError> {
    without_work_claim_inner(channel, payload).map_err(|e| JsError::new(&e))
}

/// `notADeviceRefusal`.
fn not_a_device_refusal_inner(channel: String) -> Result<String, String> {
    let out = port::not_a_device_refusal(channel)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__notADeviceRefusal")]
pub fn not_a_device_refusal(channel: String) -> Result<String, JsError> {
    not_a_device_refusal_inner(channel).map_err(|e| JsError::new(&e))
}

/// `isUnauthenticatedChannel`.
fn is_unauthenticated_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_unauthenticated_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isUnauthenticatedChannel")]
pub fn is_unauthenticated_channel(channel: String) -> Result<bool, JsError> {
    is_unauthenticated_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `isAdminOnlyChannel`.
fn is_admin_only_channel_inner(channel: String) -> Result<bool, String> {
    let out = port::is_admin_only_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__isAdminOnlyChannel")]
pub fn is_admin_only_channel(channel: String) -> Result<bool, JsError> {
    is_admin_only_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `notAnAdminRefusal`.
fn not_an_admin_refusal_inner(channel: String) -> Result<String, String> {
    let out = port::not_an_admin_refusal(channel)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__notAnAdminRefusal")]
pub fn not_an_admin_refusal(channel: String) -> Result<String, JsError> {
    not_an_admin_refusal_inner(channel).map_err(|e| JsError::new(&e))
}

/// `pushWireChannel`.
fn push_wire_channel_inner(push_channel: String) -> Result<String, String> {
    let push_channel = crate::js::from_json(&push_channel)?;
    let out = port::push_wire_channel(push_channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_ipc_rs__pushWireChannel")]
pub fn push_wire_channel(push_channel: String) -> Result<String, JsError> {
    push_wire_channel_inner(push_channel).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_ipc_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_ipc_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_ipc_rs__rustAnythingWireOut")]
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

static S_IPC_REQUEST_BYTES_0: wire::Schema = wire::Schema::Dyn;

/// `ipcRequestBytes` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__ipcRequestBytesWire")]
pub fn ipc_request_bytes_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let payload: serde_json::Value = wire::read_value(r, &S_IPC_REQUEST_BYTES_0)?;
        let out = &port::ipc_request_bytes(payload)?;
        w.f64(*out);
        Ok(())
    })
}

static S_MACHINE_ONLY_REFUSAL_0: wire::Schema = wire::Schema::Dyn;
static S_MACHINE_ONLY_REFUSAL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "error",
        wire::Schema::Obj(&[
            ("message", wire::Schema::Str16),
            (
                "issues",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("code", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "lock",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("locked", wire::Schema::Bool),
                    ("section", wire::Schema::Dyn),
                    ("publishedBy", wire::Schema::OptJs(&wire::Schema::Str16)),
                ])),
            ),
        ]),
    ),
]);

/// `machineOnlyRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__machineOnlyRefusalWire")]
pub fn machine_only_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: serde_json::Value = wire::read_value(r, &S_MACHINE_ONLY_REFUSAL_0)?;
        let out = &port::machine_only_refusal(channel)?;
        wire::write_value(w, out, &S_MACHINE_ONLY_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_SECTION_LOCKED_REFUSAL_0: wire::Schema = wire::Schema::Dyn;
static S_SECTION_LOCKED_REFUSAL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "error",
        wire::Schema::Obj(&[
            ("message", wire::Schema::Str16),
            (
                "issues",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("code", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "lock",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("locked", wire::Schema::Bool),
                    ("section", wire::Schema::Dyn),
                    ("publishedBy", wire::Schema::OptJs(&wire::Schema::Str16)),
                ])),
            ),
        ]),
    ),
]);

/// `sectionLockedRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__sectionLockedRefusalWire")]
pub fn section_locked_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let lock: serde_json::Value = wire::read_value(r, &S_SECTION_LOCKED_REFUSAL_0)?;
        let out = &port::section_locked_refusal(lock)?;
        wire::write_value(w, out, &S_SECTION_LOCKED_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_NOT_A_DESKTOP_REFUSAL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "error",
        wire::Schema::Obj(&[
            ("message", wire::Schema::Str16),
            (
                "issues",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("code", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "lock",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("locked", wire::Schema::Bool),
                    ("section", wire::Schema::Dyn),
                    ("publishedBy", wire::Schema::OptJs(&wire::Schema::Str16)),
                ])),
            ),
        ]),
    ),
]);

/// `notADesktopRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__notADesktopRefusalWire")]
pub fn not_a_desktop_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let out = &port::not_a_desktop_refusal(channel)?;
        wire::write_value(w, out, &S_NOT_A_DESKTOP_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_WITH_DEVICE_IDENTITY_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_DEVICE_IDENTITY_OUT: wire::Schema = wire::Schema::Dyn;

/// `withDeviceIdentity` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withDeviceIdentityWire")]
pub fn with_device_identity_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITH_DEVICE_IDENTITY_1)?;
        let device_id: String = r.string16()?;
        let out = &port::with_device_identity(channel, payload, device_id)?;
        wire::write_value(w, out, &S_WITH_DEVICE_IDENTITY_OUT)?;
        Ok(())
    })
}

static S_WITH_ACTING_DEVICE_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_ACTING_DEVICE_OUT: wire::Schema = wire::Schema::Dyn;

/// `withActingDevice` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withActingDeviceWire")]
pub fn with_acting_device_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITH_ACTING_DEVICE_1)?;
        let device_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::with_acting_device(channel, payload, device_id)?;
        wire::write_value(w, out, &S_WITH_ACTING_DEVICE_OUT)?;
        Ok(())
    })
}

static S_WITH_MCP_CLIENT_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_MCP_CLIENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `withMcpClient` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withMcpClientWire")]
pub fn with_mcp_client_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITH_MCP_CLIENT_1)?;
        let out = &port::with_mcp_client(channel, payload)?;
        wire::write_value(w, out, &S_WITH_MCP_CLIENT_OUT)?;
        Ok(())
    })
}

static S_WITH_ACTING_AGENT_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_ACTING_AGENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `withActingAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withActingAgentWire")]
pub fn with_acting_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITH_ACTING_AGENT_1)?;
        let agent_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::with_acting_agent(channel, payload, agent_id)?;
        wire::write_value(w, out, &S_WITH_ACTING_AGENT_OUT)?;
        Ok(())
    })
}

static S_WITH_PATHS_FROM_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_PATHS_FROM_2: wire::Schema = wire::Schema::Dyn;
static S_WITH_PATHS_FROM_OUT: wire::Schema = wire::Schema::Dyn;

/// `withPathsFrom` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withPathsFromWire")]
pub fn with_paths_from_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITH_PATHS_FROM_1)?;
        let from: serde_json::Value = wire::read_value(r, &S_WITH_PATHS_FROM_2)?;
        let out = &port::with_paths_from(channel, payload, from)?;
        wire::write_value(w, out, &S_WITH_PATHS_FROM_OUT)?;
        Ok(())
    })
}

static S_WITHOUT_WORK_CLAIM_1: wire::Schema = wire::Schema::Dyn;
static S_WITHOUT_WORK_CLAIM_OUT: wire::Schema = wire::Schema::Dyn;

/// `withoutWorkClaim` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__withoutWorkClaimWire")]
pub fn without_work_claim_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let payload: serde_json::Value = wire::read_value(r, &S_WITHOUT_WORK_CLAIM_1)?;
        let out = &port::without_work_claim(channel, payload)?;
        wire::write_value(w, out, &S_WITHOUT_WORK_CLAIM_OUT)?;
        Ok(())
    })
}

static S_NOT_A_DEVICE_REFUSAL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "error",
        wire::Schema::Obj(&[
            ("message", wire::Schema::Str16),
            (
                "issues",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("code", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "lock",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("locked", wire::Schema::Bool),
                    ("section", wire::Schema::Dyn),
                    ("publishedBy", wire::Schema::OptJs(&wire::Schema::Str16)),
                ])),
            ),
        ]),
    ),
]);

/// `notADeviceRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__notADeviceRefusalWire")]
pub fn not_a_device_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let out = &port::not_a_device_refusal(channel)?;
        wire::write_value(w, out, &S_NOT_A_DEVICE_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_NOT_AN_ADMIN_REFUSAL_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "error",
        wire::Schema::Obj(&[
            ("message", wire::Schema::Str16),
            (
                "issues",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("code", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "lock",
                wire::Schema::OptJs(&wire::Schema::Obj(&[
                    ("locked", wire::Schema::Bool),
                    ("section", wire::Schema::Dyn),
                    ("publishedBy", wire::Schema::OptJs(&wire::Schema::Str16)),
                ])),
            ),
        ]),
    ),
]);

/// `notAnAdminRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__notAnAdminRefusalWire")]
pub fn not_an_admin_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let out = &port::not_an_admin_refusal(channel)?;
        wire::write_value(w, out, &S_NOT_AN_ADMIN_REFUSAL_OUT)?;
        Ok(())
    })
}

static S_PUSH_WIRE_CHANNEL_0: wire::Schema = wire::Schema::Dyn;

/// `pushWireChannel` over the binary wire.
#[wasm_bindgen(js_name = "core_ipc_rs__pushWireChannelWire")]
pub fn push_wire_channel_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let push_channel: serde_json::Value = wire::read_value(r, &S_PUSH_WIRE_CHANNEL_0)?;
        let out = &port::push_wire_channel(push_channel)?;
        w.string16(out);
        Ok(())
    })
}
