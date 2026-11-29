//! `packages/core/src/identity.ts`: the bindings of rust/core-identity-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-identity-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-identity-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `invitationPath`.
fn invitation_path_inner(code: String) -> Result<String, String> {
    let out = port::invitation_path(code)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_identity_rs__invitationPath")]
pub fn invitation_path(code: String) -> Result<String, JsError> {
    invitation_path_inner(code).map_err(|e| JsError::new(&e))
}

/// `invitationCodeFrom`.
fn invitation_code_from_inner(pathname: String) -> Result<String, String> {
    let out = port::invitation_code_from(pathname)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_identity_rs__invitationCodeFrom")]
pub fn invitation_code_from(pathname: String) -> Result<String, JsError> {
    invitation_code_from_inner(pathname).map_err(|e| JsError::new(&e))
}

/// `invitationLinkFrom`.
fn invitation_link_from_inner(link: String) -> Result<String, String> {
    let out = port::invitation_link_from(link)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_identity_rs__invitationLinkFrom")]
pub fn invitation_link_from(link: String) -> Result<String, JsError> {
    invitation_link_from_inner(link).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_identity_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_identity_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_identity_rs__rustAnythingWireOut")]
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

static S_INVITATION_CODE_FROM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `invitationCodeFrom` over the binary wire.
#[wasm_bindgen(js_name = "core_identity_rs__invitationCodeFromWire")]
pub fn invitation_code_from_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let pathname: String = r.string16()?;
        let out = &port::invitation_code_from(pathname)?;
        wire::write_value(w, out, &S_INVITATION_CODE_FROM_OUT)?;
        Ok(())
    })
}

static S_INVITATION_LINK_FROM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("address", wire::Schema::Str16),
    ("code", wire::Schema::Str16),
]));

/// `invitationLinkFrom` over the binary wire.
#[wasm_bindgen(js_name = "core_identity_rs__invitationLinkFromWire")]
pub fn invitation_link_from_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let link: String = r.string16()?;
        let out = &port::invitation_link_from(link)?;
        wire::write_value(w, out, &S_INVITATION_LINK_FROM_OUT)?;
        Ok(())
    })
}
