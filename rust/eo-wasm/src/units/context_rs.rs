//! `packages/engine/src/context.ts`: the bindings of rust/context-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../context-rs/src/port.rs"]
pub mod port;
#[path = "../../../context-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `estimateTokens`.
fn estimate_tokens_inner(text: String) -> Result<f64, String> {
    let out = port::estimate_tokens(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "context_rs__estimateTokens")]
pub fn estimate_tokens(text: String) -> Result<f64, JsError> {
    estimate_tokens_inner(text).map_err(|e| JsError::new(&e))
}

/// `fitCommentThread`.
fn fit_comment_thread_inner(
    comments: String,
    token_budget: String,
    options: String,
) -> Result<String, String> {
    let comments = crate::js::from_json(&comments)?;
    let token_budget = crate::js::from_json(&token_budget)?;
    let options = crate::js::from_json(&options)?;
    let out = port::fit_comment_thread(comments, token_budget, options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "context_rs__fitCommentThread")]
pub fn fit_comment_thread(
    comments: String,
    token_budget: String,
    options: String,
) -> Result<String, JsError> {
    fit_comment_thread_inner(comments, token_budget, options).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "context_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "context_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "context_rs__rustAnythingWireOut")]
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

static S_FIT_COMMENT_THREAD_0: wire::Schema = wire::Schema::Dyn;
static S_FIT_COMMENT_THREAD_1: wire::Schema = wire::Schema::Dyn;
static S_FIT_COMMENT_THREAD_2: wire::Schema = wire::Schema::Dyn;
static S_FIT_COMMENT_THREAD_OUT: wire::Schema = wire::Schema::Obj(&[
    ("text", wire::Schema::Str16),
    ("droppedCount", wire::Schema::Num),
]);

/// `fitCommentThread` over the binary wire.
#[wasm_bindgen(js_name = "context_rs__fitCommentThreadWire")]
pub fn fit_comment_thread_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let comments: Value = wire::read_value(r, &S_FIT_COMMENT_THREAD_0)?;
        let token_budget: Value = wire::read_value(r, &S_FIT_COMMENT_THREAD_1)?;
        let options: Value = wire::read_value(r, &S_FIT_COMMENT_THREAD_2)?;
        let out = &port::fit_comment_thread(comments, token_budget, options)?;
        wire::write_value(w, out, &S_FIT_COMMENT_THREAD_OUT)?;
        Ok(())
    })
}
