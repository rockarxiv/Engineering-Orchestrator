//! JS bindings for `packages/core/src/skill-write-tools.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;

/// `skillToolNotServed`.
fn skill_tool_not_served_inner(tool: String) -> Result<String, String> {
    let out = port::skill_tool_not_served(tool)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "skillToolNotServed")]
pub fn skill_tool_not_served(tool: String) -> Result<String, JsError> {
    skill_tool_not_served_inner(tool).map_err(|e| JsError::new(&e))
}
