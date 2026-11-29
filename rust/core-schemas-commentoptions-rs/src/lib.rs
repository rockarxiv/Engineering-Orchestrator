//! JS bindings for `packages/core/src/schemas/commentOptions.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `isCommentAction`.
fn is_comment_action_inner(option: String) -> Result<bool, String> {
    let option = crate::js::from_json(&option)?;
    let out = port::is_comment_action(option)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isCommentAction")]
pub fn is_comment_action(option: String) -> Result<bool, JsError> {
    is_comment_action_inner(option).map_err(|e| JsError::new(&e))
}

/// `answerOptions`.
fn answer_options_inner(options: String) -> Result<Vec<String>, String> {
    let options = crate::js::from_json(&options)?;
    let out = port::answer_options(options)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "answerOptions")]
pub fn answer_options(options: String) -> Result<Vec<String>, JsError> {
    answer_options_inner(options).map_err(|e| JsError::new(&e))
}

/// `actionOptions`.
fn action_options_inner(options: String) -> Result<String, String> {
    let options = crate::js::from_json(&options)?;
    let out = port::action_options(options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "actionOptions")]
pub fn action_options(options: String) -> Result<String, JsError> {
    action_options_inner(options).map_err(|e| JsError::new(&e))
}

/// `parseStoredCommentOptions`.
fn parse_stored_comment_options_inner(stored: String) -> Result<String, String> {
    let stored = crate::js::from_json(&stored)?;
    let out = port::parse_stored_comment_options(stored)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "parseStoredCommentOptions")]
pub fn parse_stored_comment_options(stored: String) -> Result<String, JsError> {
    parse_stored_comment_options_inner(stored).map_err(|e| JsError::new(&e))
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

static S_IS_COMMENT_ACTION_0: wire::Schema = wire::Schema::Dyn;

/// `isCommentAction` over the binary wire.
#[wasm_bindgen(js_name = "isCommentActionWire")]
pub fn is_comment_action_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let option: serde_json::Value = wire::read_value(r, &S_IS_COMMENT_ACTION_0)?;
        let out = &port::is_comment_action(option)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_ANSWER_OPTIONS_0: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn));

/// `answerOptions` over the binary wire.
#[wasm_bindgen(js_name = "answerOptionsWire")]
pub fn answer_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let options: Option<Vec<serde_json::Value>> =
            r.opt_js(|r| r.list(|r| wire::read_value(r, S_ANSWER_OPTIONS_0.inner().inner())))?;
        let out = &port::answer_options(options)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

static S_ACTION_OPTIONS_0: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn));
static S_ACTION_OPTIONS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `actionOptions` over the binary wire.
#[wasm_bindgen(js_name = "actionOptionsWire")]
pub fn action_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let options: Option<Vec<serde_json::Value>> =
            r.opt_js(|r| r.list(|r| wire::read_value(r, S_ACTION_OPTIONS_0.inner().inner())))?;
        let out = &port::action_options(options)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_ACTION_OPTIONS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_PARSE_STORED_COMMENT_OPTIONS_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_STORED_COMMENT_OPTIONS_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn));

/// `parseStoredCommentOptions` over the binary wire.
#[wasm_bindgen(js_name = "parseStoredCommentOptionsWire")]
pub fn parse_stored_comment_options_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stored: serde_json::Value = wire::read_value(r, &S_PARSE_STORED_COMMENT_OPTIONS_0)?;
        let out = &port::parse_stored_comment_options(stored)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.tag(1);
                w.count(x0.len());
                for x1 in x0.iter() {
                    wire::write_value(w, x1, S_PARSE_STORED_COMMENT_OPTIONS_OUT.inner().inner())?;
                }
            }
            None => w.tag(2),
        }
        Ok(())
    })
}
