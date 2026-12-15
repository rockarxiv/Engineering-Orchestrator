//! `packages/core/src/messages.ts`: the bindings of rust/core-messages-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-messages-rs/src/port.rs"]
pub mod port;
#[path = "core_messages_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `handledByWords`.
fn handled_by_words_inner(by: String, to_the_person: Option<bool>) -> Result<String, String> {
    let by = crate::js::from_json(&by)?;
    let out = port::handled_by_words(by, to_the_person)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_messages_rs__handledByWords")]
pub fn handled_by_words(by: String, to_the_person: Option<bool>) -> Result<String, JsError> {
    handled_by_words_inner(by, to_the_person).map_err(|e| JsError::new(&e))
}

/// `messageHandledWords`.
fn message_handled_words_inner(
    message: String,
    to_the_person: Option<bool>,
) -> Result<String, String> {
    let message = crate::js::from_json(&message)?;
    let out = port::message_handled_words(message, to_the_person)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_messages_rs__messageHandledWords")]
pub fn message_handled_words(
    message: String,
    to_the_person: Option<bool>,
) -> Result<String, JsError> {
    message_handled_words_inner(message, to_the_person).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_messages_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_messages_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_messages_rs__rustAnythingWireOut")]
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

static S_HANDLED_BY_WORDS_0: wire::Schema = wire::Schema::Dyn;
static S_HANDLED_BY_WORDS_OUT: wire::Schema = wire::Schema::Str16;

/// `handledByWords` over the binary wire.
#[wasm_bindgen(js_name = "core_messages_rs__handledByWordsWire")]
pub fn handled_by_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let by: Value = wire::read_value(r, &S_HANDLED_BY_WORDS_0)?;
        let to_the_person: Option<bool> = r.opt_js(|r| r.bool())?;
        let out = &port::handled_by_words(by, to_the_person)?;
        wire::write_value(w, out, &S_HANDLED_BY_WORDS_OUT)?;
        Ok(())
    })
}

static S_MESSAGE_HANDLED_WORDS_0: wire::Schema = wire::Schema::Dyn;
static S_MESSAGE_HANDLED_WORDS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `messageHandledWords` over the binary wire.
#[wasm_bindgen(js_name = "core_messages_rs__messageHandledWordsWire")]
pub fn message_handled_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let message: Value = wire::read_value(r, &S_MESSAGE_HANDLED_WORDS_0)?;
        let to_the_person: Option<bool> = r.opt_js(|r| r.bool())?;
        let out = &port::message_handled_words(message, to_the_person)?;
        wire::write_value(w, out, &S_MESSAGE_HANDLED_WORDS_OUT)?;
        Ok(())
    })
}
