//! `packages/engine/src/replies.ts`: the bindings of rust/replies-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

#[path = "../../../replies-rs/src/port.rs"]
pub mod port;

/// `unwrapAnswer`.
fn unwrap_answer_inner(text: String) -> Result<String, String> {
    let out = port::unwrap_answer(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "replies_rs__unwrapAnswer")]
pub fn unwrap_answer(text: String) -> Result<String, JsError> {
    unwrap_answer_inner(text).map_err(|e| JsError::new(&e))
}
