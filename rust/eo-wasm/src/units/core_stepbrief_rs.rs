//! `packages/core/src/stepBrief.ts`: the bindings of rust/core-stepbrief-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-stepbrief-rs/src/port.rs"]
pub mod port;
#[path = "core_stepbrief_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `storedBrief`.
fn stored_brief_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::stored_brief(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_stepbrief_rs__storedBrief")]
pub fn stored_brief(value: String) -> Result<String, JsError> {
    stored_brief_inner(value).map_err(|e| JsError::new(&e))
}

/// `isCommentKind`.
fn is_comment_kind_inner(kind: String) -> Result<bool, String> {
    let out = port::is_comment_kind(kind)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_stepbrief_rs__isCommentKind")]
pub fn is_comment_kind(kind: String) -> Result<bool, JsError> {
    is_comment_kind_inner(kind).map_err(|e| JsError::new(&e))
}

/// `briefPartWords`.
fn brief_part_words_inner(part: String, step_names: String) -> Result<String, String> {
    let part = crate::js::from_json(&part)?;
    let step_names = crate::js::from_json(&step_names)?;
    let out = port::brief_part_words(part, step_names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_stepbrief_rs__briefPartWords")]
pub fn brief_part_words(part: String, step_names: String) -> Result<String, JsError> {
    brief_part_words_inner(part, step_names).map_err(|e| JsError::new(&e))
}

/// `briefWords`.
fn brief_words_inner(brief: String, step_names: String) -> Result<String, String> {
    let brief = crate::js::from_json(&brief)?;
    let step_names = crate::js::from_json(&step_names)?;
    let out = port::brief_words(brief, step_names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_stepbrief_rs__briefWords")]
pub fn brief_words(brief: String, step_names: String) -> Result<String, JsError> {
    brief_words_inner(brief, step_names).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_stepbrief_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_stepbrief_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_stepbrief_rs__rustAnythingWireOut")]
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

static S_STORED_BRIEF_0: wire::Schema = wire::Schema::Dyn;
static S_STORED_BRIEF_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn));

/// `storedBrief` over the binary wire.
#[wasm_bindgen(js_name = "core_stepbrief_rs__storedBriefWire")]
pub fn stored_brief_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: Value = wire::read_value(r, &S_STORED_BRIEF_0)?;
        let out = &port::stored_brief(value)?;
        wire::write_value(w, out, &S_STORED_BRIEF_OUT)?;
        Ok(())
    })
}

static S_BRIEF_PART_WORDS_0: wire::Schema = wire::Schema::Dyn;

/// `briefPartWords` over the binary wire.
#[wasm_bindgen(js_name = "core_stepbrief_rs__briefPartWordsWire")]
pub fn brief_part_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let part: Value = wire::read_value(r, &S_BRIEF_PART_WORDS_0)?;
        let step_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::brief_part_words(part, step_names)?;
        w.string16(out);
        Ok(())
    })
}

/// `briefWords` over the binary wire.
#[wasm_bindgen(js_name = "core_stepbrief_rs__briefWordsWire")]
pub fn brief_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let brief: Option<Value> = wire::read_dyn_opt(r)?;
        let step_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::brief_words(brief, step_names)?;
        w.string16(out);
        Ok(())
    })
}
