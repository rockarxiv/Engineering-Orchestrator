//! `packages/core/src/templateStatus.ts`: the bindings of rust/core-templatestatus-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-templatestatus-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-templatestatus-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `templateVersionLabel`.
fn template_version_label_inner(version: String) -> Result<String, String> {
    let out = port::template_version_label(version)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateVersionLabel")]
pub fn template_version_label(version: String) -> Result<String, JsError> {
    template_version_label_inner(version).map_err(|e| JsError::new(&e))
}

/// `templateOriginLabel`.
fn template_origin_label_inner(origin: String) -> Result<String, String> {
    let origin = crate::js::from_json(&origin)?;
    let out = port::template_origin_label(origin)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateOriginLabel")]
pub fn template_origin_label(origin: String) -> Result<String, JsError> {
    template_origin_label_inner(origin).map_err(|e| JsError::new(&e))
}

/// `templateUpdatedLabel`.
fn template_updated_label_inner(updated: String) -> Result<String, String> {
    let updated = crate::js::from_json(&updated)?;
    let out = port::template_updated_label(updated)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateUpdatedLabel")]
pub fn template_updated_label(updated: String) -> Result<String, JsError> {
    template_updated_label_inner(updated).map_err(|e| JsError::new(&e))
}

/// `templateWaitingLabel`.
fn template_waiting_label_inner(waiting: String) -> Result<String, String> {
    let waiting = crate::js::from_json(&waiting)?;
    let out = port::template_waiting_label(waiting)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateWaitingLabel")]
pub fn template_waiting_label(waiting: String) -> Result<String, JsError> {
    template_waiting_label_inner(waiting).map_err(|e| JsError::new(&e))
}

/// `templateUpdateAuthor`.
fn template_update_author_inner(slug: String, version: String) -> Result<String, String> {
    let out = port::template_update_author(slug, version)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateUpdateAuthor")]
pub fn template_update_author(slug: String, version: String) -> Result<String, JsError> {
    template_update_author_inner(slug, version).map_err(|e| JsError::new(&e))
}

/// `templateUpdateOfAuthor`.
fn template_update_of_author_inner(created_by: String) -> Result<String, String> {
    let created_by = crate::js::from_json(&created_by)?;
    let out = port::template_update_of_author(created_by)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_templatestatus_rs__templateUpdateOfAuthor")]
pub fn template_update_of_author(created_by: String) -> Result<String, JsError> {
    template_update_of_author_inner(created_by).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_templatestatus_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_templatestatus_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_templatestatus_rs__rustAnythingWireOut")]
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

static S_TEMPLATE_ORIGIN_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `templateOriginLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_templatestatus_rs__templateOriginLabelWire")]
pub fn template_origin_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let origin: Value = wire::read_value(r, &S_TEMPLATE_ORIGIN_LABEL_0)?;
        let out = &port::template_origin_label(origin)?;
        w.string16(out);
        Ok(())
    })
}

static S_TEMPLATE_UPDATED_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `templateUpdatedLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_templatestatus_rs__templateUpdatedLabelWire")]
pub fn template_updated_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let updated: Value = wire::read_value(r, &S_TEMPLATE_UPDATED_LABEL_0)?;
        let out = &port::template_updated_label(updated)?;
        w.string16(out);
        Ok(())
    })
}

static S_TEMPLATE_WAITING_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `templateWaitingLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_templatestatus_rs__templateWaitingLabelWire")]
pub fn template_waiting_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let waiting: Value = wire::read_value(r, &S_TEMPLATE_WAITING_LABEL_0)?;
        let out = &port::template_waiting_label(waiting)?;
        w.string16(out);
        Ok(())
    })
}

static S_TEMPLATE_UPDATE_OF_AUTHOR_0: wire::Schema = wire::Schema::Dyn;
static S_TEMPLATE_UPDATE_OF_AUTHOR_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("slug", wire::Schema::Str16),
    ("version", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `templateUpdateOfAuthor` over the binary wire.
#[wasm_bindgen(js_name = "core_templatestatus_rs__templateUpdateOfAuthorWire")]
pub fn template_update_of_author_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let created_by: Value = wire::read_value(r, &S_TEMPLATE_UPDATE_OF_AUTHOR_0)?;
        let out = &port::template_update_of_author(created_by)?;
        wire::write_value(w, out, &S_TEMPLATE_UPDATE_OF_AUTHOR_OUT)?;
        Ok(())
    })
}
