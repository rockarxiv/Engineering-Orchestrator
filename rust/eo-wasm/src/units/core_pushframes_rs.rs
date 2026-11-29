//! `packages/core/src/pushFrames.ts`: the bindings of rust/core-pushframes-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-pushframes-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-pushframes-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `parsePushFrame`.
fn parse_push_frame_inner(frame: String) -> Result<String, String> {
    let out = port::parse_push_frame(frame)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_pushframes_rs__parsePushFrame")]
pub fn parse_push_frame(frame: String) -> Result<String, JsError> {
    parse_push_frame_inner(frame).map_err(|e| JsError::new(&e))
}

/// `readPushFrames`.
fn read_push_frames_inner(buffer: String) -> Result<String, String> {
    let out = port::read_push_frames(buffer)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_pushframes_rs__readPushFrames")]
pub fn read_push_frames(buffer: String) -> Result<String, JsError> {
    read_push_frames_inner(buffer).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_pushframes_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_pushframes_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_pushframes_rs__rustAnythingWireOut")]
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

static S_PARSE_PUSH_FRAME_OUT: wire::Schema = wire::Schema::Obj(&[
    ("event", wire::Schema::Str16),
    ("id", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("data", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `parsePushFrame` over the binary wire.
#[wasm_bindgen(js_name = "core_pushframes_rs__parsePushFrameWire")]
pub fn parse_push_frame_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let frame: String = r.string16()?;
        let out = &port::parse_push_frame(frame)?;
        wire::write_value(w, out, &S_PARSE_PUSH_FRAME_OUT)?;
        Ok(())
    })
}

static S_READ_PUSH_FRAMES_OUT: wire::Schema = wire::Schema::Obj(&[
    ("frames", wire::Schema::List(&wire::Schema::Str16)),
    ("rest", wire::Schema::Str16),
]);

/// `readPushFrames` over the binary wire.
#[wasm_bindgen(js_name = "core_pushframes_rs__readPushFramesWire")]
pub fn read_push_frames_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let buffer: String = r.string16()?;
        let out = &port::read_push_frames(buffer)?;
        wire::write_value(w, out, &S_READ_PUSH_FRAMES_OUT)?;
        Ok(())
    })
}
