//! JS bindings for `packages/core/src/sections.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `isPublishedSection`.
fn is_published_section_inner(value: String) -> Result<bool, String> {
    let out = port::is_published_section(value)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isPublishedSection")]
pub fn is_published_section(value: String) -> Result<bool, JsError> {
    is_published_section_inner(value).map_err(|e| JsError::new(&e))
}

/// `lockedSectionsFor`.
fn locked_sections_for_inner(channel: String) -> Result<String, String> {
    let out = port::locked_sections_for(channel)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "lockedSectionsFor")]
pub fn locked_sections_for(channel: String) -> Result<String, JsError> {
    locked_sections_for_inner(channel).map_err(|e| JsError::new(&e))
}

/// `sectionLockedMessage`.
fn section_locked_message_inner(lock: String) -> Result<String, String> {
    let lock = crate::js::from_json(&lock)?;
    let out = port::section_locked_message(lock)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "sectionLockedMessage")]
pub fn section_locked_message(lock: String) -> Result<String, JsError> {
    section_locked_message_inner(lock).map_err(|e| JsError::new(&e))
}

/// `sectionLockedLine`.
fn section_locked_line_inner(lock: String) -> Result<String, String> {
    let lock = crate::js::from_json(&lock)?;
    let out = port::section_locked_line(lock)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "sectionLockedLine")]
pub fn section_locked_line(lock: String) -> Result<String, JsError> {
    section_locked_line_inner(lock).map_err(|e| JsError::new(&e))
}

/// `publishConfirmation`.
fn publish_confirmation_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::publish_confirmation(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "publishConfirmation")]
pub fn publish_confirmation(input: String) -> Result<String, JsError> {
    publish_confirmation_inner(input).map_err(|e| JsError::new(&e))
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

static S_LOCKED_SECTIONS_FOR_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `lockedSectionsFor` over the binary wire.
#[wasm_bindgen(js_name = "lockedSectionsForWire")]
pub fn locked_sections_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: String = r.string16()?;
        let out = &port::locked_sections_for(channel)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_LOCKED_SECTIONS_FOR_OUT.inner())?;
        }
        Ok(())
    })
}

static S_SECTION_LOCKED_MESSAGE_0: wire::Schema = wire::Schema::Dyn;

/// `sectionLockedMessage` over the binary wire.
#[wasm_bindgen(js_name = "sectionLockedMessageWire")]
pub fn section_locked_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let lock: serde_json::Value = wire::read_value(r, &S_SECTION_LOCKED_MESSAGE_0)?;
        let out = &port::section_locked_message(lock)?;
        w.string16(out);
        Ok(())
    })
}

static S_SECTION_LOCKED_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `sectionLockedLine` over the binary wire.
#[wasm_bindgen(js_name = "sectionLockedLineWire")]
pub fn section_locked_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let lock: serde_json::Value = wire::read_value(r, &S_SECTION_LOCKED_LINE_0)?;
        let out = &port::section_locked_line(lock)?;
        w.string16(out);
        Ok(())
    })
}

static S_PUBLISH_CONFIRMATION_0: wire::Schema = wire::Schema::Dyn;

/// `publishConfirmation` over the binary wire.
#[wasm_bindgen(js_name = "publishConfirmationWire")]
pub fn publish_confirmation_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_PUBLISH_CONFIRMATION_0)?;
        let out = &port::publish_confirmation(input)?;
        w.string16(out);
        Ok(())
    })
}
