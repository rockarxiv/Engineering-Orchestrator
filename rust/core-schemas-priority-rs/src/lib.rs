//! JS bindings for `packages/core/src/schemas/priority.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;
pub mod utf16;

/// `priorityLabel`.
fn priority_label_inner(priority: f64) -> Result<String, String> {
    let out = port::priority_label(priority)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "priorityLabel")]
pub fn priority_label(priority: f64) -> Result<String, JsError> {
    priority_label_inner(priority).map_err(|e| JsError::new(&e))
}
