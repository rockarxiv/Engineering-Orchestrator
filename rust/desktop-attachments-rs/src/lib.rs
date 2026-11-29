//! JS bindings for `apps/desktop/src/main/attachments/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;
pub mod utf16;

/// `noDirectoryProblem`.
fn no_directory_problem_inner(lead: Option<String>) -> Result<String, String> {
    let out = port::no_directory_problem(lead)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "noDirectoryProblem")]
pub fn no_directory_problem(lead: Option<String>) -> Result<String, JsError> {
    no_directory_problem_inner(lead).map_err(|e| JsError::new(&e))
}
