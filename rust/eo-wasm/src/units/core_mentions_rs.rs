//! `packages/core/src/mentions.ts`: the bindings of rust/core-mentions-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

#[path = "../../../core-mentions-rs/src/port.rs"]
pub mod port;
pub use crate::utf16;

/// `extractMentionTokens`.
fn extract_mention_tokens_inner(body: String) -> Result<Vec<String>, String> {
    let out = port::extract_mention_tokens(body)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_mentions_rs__extractMentionTokens")]
pub fn extract_mention_tokens(body: String) -> Result<Vec<String>, JsError> {
    extract_mention_tokens_inner(body).map_err(|e| JsError::new(&e))
}

/// `normalizeMentionToken`.
fn normalize_mention_token_inner(token: String) -> Result<String, String> {
    let out = port::normalize_mention_token(token)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_mentions_rs__normalizeMentionToken")]
pub fn normalize_mention_token(token: String) -> Result<String, JsError> {
    normalize_mention_token_inner(token).map_err(|e| JsError::new(&e))
}

/// `mentionMatches`.
fn mention_matches_inner(normalized_token: String, name_or_role: String) -> Result<bool, String> {
    let out = port::mention_matches(normalized_token, name_or_role)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_mentions_rs__mentionMatches")]
pub fn mention_matches(normalized_token: String, name_or_role: String) -> Result<bool, JsError> {
    mention_matches_inner(normalized_token, name_or_role).map_err(|e| JsError::new(&e))
}

/// `asksToRerun`.
fn asks_to_rerun_inner(body: String) -> Result<bool, String> {
    let out = port::asks_to_rerun(body)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_mentions_rs__asksToRerun")]
pub fn asks_to_rerun(body: String) -> Result<bool, JsError> {
    asks_to_rerun_inner(body).map_err(|e| JsError::new(&e))
}
