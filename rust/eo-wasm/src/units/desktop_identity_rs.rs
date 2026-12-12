//! `apps/desktop/src/main/identity/`: the bindings of rust/desktop-identity-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-identity-rs/src/port.rs"]
pub mod port;
#[path = "desktop_identity_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `humanAuthor`.
fn human_author_inner(caller: String) -> Result<String, String> {
    let caller = crate::js::from_json(&caller)?;
    let out = port::human_author(caller)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_identity_rs__humanAuthor")]
pub fn human_author(caller: String) -> Result<String, JsError> {
    human_author_inner(caller).map_err(|e| JsError::new(&e))
}

/// `actingDevice`.
fn acting_device_inner(caller: String) -> Result<String, String> {
    let caller = crate::js::from_json(&caller)?;
    let out = port::acting_device(caller)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_identity_rs__actingDevice")]
pub fn acting_device(caller: String) -> Result<String, JsError> {
    acting_device_inner(caller).map_err(|e| JsError::new(&e))
}

/// `personView`.
fn person_view_inner(person: String) -> Result<String, String> {
    let person = crate::js::from_json(&person)?;
    let out = port::person_view(person)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_identity_rs__personView")]
pub fn person_view(person: String) -> Result<String, JsError> {
    person_view_inner(person).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_identity_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_identity_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_identity_rs__rustAnythingWireOut")]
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

static S_HUMAN_AUTHOR_0: wire::Schema = wire::Schema::Dyn;
static S_HUMAN_AUTHOR_OUT: wire::Schema = wire::Schema::Dyn;

/// `humanAuthor` over the binary wire.
#[wasm_bindgen(js_name = "desktop_identity_rs__humanAuthorWire")]
pub fn human_author_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let caller: serde_json::Value = wire::read_value(r, &S_HUMAN_AUTHOR_0)?;
        let out = &port::human_author(caller)?;
        wire::write_value(w, out, &S_HUMAN_AUTHOR_OUT)?;
        Ok(())
    })
}

static S_ACTING_DEVICE_0: wire::Schema = wire::Schema::Dyn;
static S_ACTING_DEVICE_OUT: wire::Schema =
    wire::Schema::Obj(&[("deviceId", wire::Schema::OptJs(&wire::Schema::Str16))]);

/// `actingDevice` over the binary wire.
#[wasm_bindgen(js_name = "desktop_identity_rs__actingDeviceWire")]
pub fn acting_device_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let caller: serde_json::Value = wire::read_value(r, &S_ACTING_DEVICE_0)?;
        let out = &port::acting_device(caller)?;
        wire::write_value(w, out, &S_ACTING_DEVICE_OUT)?;
        Ok(())
    })
}

static S_PERSON_VIEW_0: wire::Schema = wire::Schema::Dyn;
static S_PERSON_VIEW_OUT: wire::Schema = wire::Schema::Dyn;

/// `personView` over the binary wire.
#[wasm_bindgen(js_name = "desktop_identity_rs__personViewWire")]
pub fn person_view_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let person: serde_json::Value = wire::read_value(r, &S_PERSON_VIEW_0)?;
        let out = &port::person_view(person)?;
        wire::write_value(w, out, &S_PERSON_VIEW_OUT)?;
        Ok(())
    })
}
