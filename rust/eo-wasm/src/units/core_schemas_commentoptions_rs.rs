//! `packages/core/src/schemas/commentOptions.ts`: the bindings of rust/core-schemas-commentoptions-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-commentoptions-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_commentoptions_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `isCommentAction`.
fn is_comment_action_inner(option: String) -> Result<bool, String> {
    let option = crate::js::from_json(&option)?;
    let out = port::is_comment_action(option)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__isCommentAction")]
pub fn is_comment_action(option: String) -> Result<bool, JsError> {
    is_comment_action_inner(option).map_err(|e| JsError::new(&e))
}

/// `answerOptions`.
fn answer_options_inner(options: String) -> Result<String, String> {
    let options = crate::js::from_json(&options)?;
    let out = port::answer_options(options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__answerOptions")]
pub fn answer_options(options: String) -> Result<String, JsError> {
    answer_options_inner(options).map_err(|e| JsError::new(&e))
}

/// `actionOptions`.
fn action_options_inner(options: String) -> Result<String, String> {
    let options = crate::js::from_json(&options)?;
    let out = port::action_options(options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__actionOptions")]
pub fn action_options(options: String) -> Result<String, JsError> {
    action_options_inner(options).map_err(|e| JsError::new(&e))
}

/// `parseStoredCommentOptions`.
fn parse_stored_comment_options_inner(stored: String) -> Result<String, String> {
    let stored = crate::js::from_json(&stored)?;
    let out = port::parse_stored_comment_options(stored)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__parseStoredCommentOptions")]
pub fn parse_stored_comment_options(stored: String) -> Result<String, JsError> {
    parse_stored_comment_options_inner(stored).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__rustAnythingWireOut")]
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

static S_IS_COMMENT_ACTION_0: wire::Schema = wire::Schema::Dyn;

/// `isCommentAction` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__isCommentActionWire")]
pub fn is_comment_action_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let option: Value = wire::read_value(r, &S_IS_COMMENT_ACTION_0)?;
        let out = &port::is_comment_action(option)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_ANSWER_OPTIONS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `answerOptions` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__answerOptionsWire")]
pub fn answer_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let options: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::answer_options(options)?;
        wire::write_value(w, out, &S_ANSWER_OPTIONS_OUT)?;
        Ok(())
    })
}

static S_ACTION_OPTIONS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `actionOptions` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__actionOptionsWire")]
pub fn action_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let options: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::action_options(options)?;
        wire::write_value(w, out, &S_ACTION_OPTIONS_OUT)?;
        Ok(())
    })
}

static S_PARSE_STORED_COMMENT_OPTIONS_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_STORED_COMMENT_OPTIONS_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn));

/// `parseStoredCommentOptions` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_commentoptions_rs__parseStoredCommentOptionsWire")]
pub fn parse_stored_comment_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stored: Value = wire::read_value(r, &S_PARSE_STORED_COMMENT_OPTIONS_0)?;
        let out = &port::parse_stored_comment_options(stored)?;
        wire::write_value(w, out, &S_PARSE_STORED_COMMENT_OPTIONS_OUT)?;
        Ok(())
    })
}
