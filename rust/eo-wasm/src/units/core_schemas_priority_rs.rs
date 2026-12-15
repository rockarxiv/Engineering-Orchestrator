//! `packages/core/src/schemas/priority.ts`: the bindings of rust/core-schemas-priority-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

#[path = "../../../core-schemas-priority-rs/src/port.rs"]
pub mod port;
pub use crate::utf16;

/// `priorityLabel`.
fn priority_label_inner(priority: f64) -> Result<String, String> {
    let out = port::priority_label(priority)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_priority_rs__priorityLabel")]
pub fn priority_label(priority: f64) -> Result<String, JsError> {
    priority_label_inner(priority).map_err(|e| JsError::new(&e))
}
