//! `apps/desktop/src/main/runtimes/`: the bindings of rust/desktop-runtimes-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

#[path = "../../../desktop-runtimes-rs/src/port.rs"]
pub mod port;
pub use crate::utf16;

/// `isSafeEntryPath`.
fn is_safe_entry_path_inner(path: String) -> Result<bool, String> {
    let out = port::is_safe_entry_path(path)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_runtimes_rs__isSafeEntryPath")]
pub fn is_safe_entry_path(path: String) -> Result<bool, JsError> {
    is_safe_entry_path_inner(path).map_err(|e| JsError::new(&e))
}
