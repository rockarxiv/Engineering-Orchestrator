//! What the supervisor asks of `roles/prompts.ts` and `roles/conversationSteps.ts` synchronously:
//! the hash that says whether EO wrote an agent's instructions, and the conversation steps with
//! the turn options a chat's step settings give.
//!
//! The rest of `prompts.ts` reads and writes the role prompt files (`loadRolePrompt`,
//! `syncRolePrompts`, `usePromptsDir`) and stays with the file system's side of W7d.

use std::fmt::Write as _;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::core::store::Outcome;

use super::thrown;

/// `promptHash(instructions)`: SHA-256 of the instructions, trimmed as `String.prototype.trim`
/// trims, in lowercase hex.
pub fn prompt_hash(instructions: &str) -> String {
    let digest = Sha256::digest(crate::ported::js_trim(instructions).as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// `ASSIST_STEP`, `ASSIST_ACTION`: the assistant's room (EO-188).
pub const ASSIST_STEP: &str = "assist";
pub const ASSIST_ACTION: &str = "assist";
/// `SCENARIO_STEP`, `SCENARIO_ACTION`: a module's scenario chat (EO-356).
pub const SCENARIO_STEP: &str = "scenario";
pub const SCENARIO_ACTION: &str = "scenario";
/// `ASSIST_SETTINGS_KEY`, `SCENARIO_SETTINGS_KEY`: where each keeps its settings in its spec.
pub const ASSIST_SETTINGS_KEY: &str = "assist";
pub const SCENARIO_SETTINGS_KEY: &str = "scenario";

/// `CONVERSATION_SETTINGS_KEY[stepId]`.
pub fn conversation_settings_key(step_id: &str) -> Option<&'static str> {
    match step_id {
        ASSIST_STEP => Some(ASSIST_SETTINGS_KEY),
        SCENARIO_STEP => Some(SCENARIO_SETTINGS_KEY),
        _ => None,
    }
}

/// `conversationTurnOptions(item)`: the gated port (`desktop-roles-conversationsteps-rs`), used
/// rather than written again.
pub fn conversation_turn_options(item: &Value) -> Outcome<Value> {
    desktop_roles_conversationsteps_rs::port::conversation_turn_options(item.clone())
        .map_err(thrown)
}
