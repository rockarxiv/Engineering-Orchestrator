//! JS bindings for `packages/engine/src/replies.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;

/// `unwrapAnswer`.
fn unwrap_answer_inner(text: String) -> Result<String, String> {
    let out = port::unwrap_answer(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "unwrapAnswer")]
pub fn unwrap_answer(text: String) -> Result<String, JsError> {
    unwrap_answer_inner(text).map_err(|e| JsError::new(&e))
}
