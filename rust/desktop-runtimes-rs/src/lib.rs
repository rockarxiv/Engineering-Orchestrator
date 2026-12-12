//! JS bindings for `apps/desktop/src/main/runtimes/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;
pub mod utf16;

/// `isSafeEntryPath`.
fn is_safe_entry_path_inner(path: String) -> Result<bool, String> {
    let out = port::is_safe_entry_path(path)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isSafeEntryPath")]
pub fn is_safe_entry_path(path: String) -> Result<bool, JsError> {
    is_safe_entry_path_inner(path).map_err(|e| JsError::new(&e))
}
