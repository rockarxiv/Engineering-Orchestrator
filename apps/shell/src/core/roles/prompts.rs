//! What the supervisor asks of `roles/prompts.ts` and `roles/conversationSteps.ts` synchronously:
//! the hash that says whether EO wrote an agent's instructions, and the conversation steps with
//! the turn options a chat's step settings give.
//!
//! And its files (rust/W7D.md, S11): `loadRolePrompt` (the role's file in the prompts directory,
//! read whole and trimmed, `ported::registry`'s) and `syncRolePrompts`, which brings every unedited
//! prompt up to the version this build ships. `usePromptsDir` has no counterpart: the directory is
//! handed to each call, as `ported::registry::load_role_prompt` takes it.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::core::store::{Outcome, Store};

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

/// `PLACEHOLDER_PREFIX`: what the seed migration writes, and what marks an agent as never having
/// been configured.
pub const PLACEHOLDER_PREFIX: &str = "TODO: placeholder instructions";

/// `SHIPPED_PROMPT_HASHES`: every default prompt EO shipped before it started recording what it
/// wrote (migration 0033), by role, and the texts that still carried a memory paragraph of their
/// own (EO-593). Generated in the TypeScript by `scripts/shipped-prompt-hashes.mjs`.
const SHIPPED_PROMPT_HASHES: &[(&str, &[&str])] = &[
    (
        "system",
        &[
            "85068d8ad4877360d03cf3f00ebcfc428c2b9024fff8568efe881f7db48a5cd3",
            "75ecf243e0a6768349f4a237d24e07bbcdc267af89a0dcd29e398db2a0be166c",
            "7e55cf1789cc6b7640017d3f34fc76087b1dbe3c7798ef775dfd70341d9050e5",
            "6101de7f53fb6738665745af2732108df052b2a1b0ccbf7cd6734756014d0b82",
            "03d59ed65847a3c63d50e123ff975e0990b118e0780a68ea608e1d497e88b021",
            "d669eff831e91f4c54bbac8b24c77ce914bf83dffa4c3f862969dbcfc730d727",
            "704ef1900a9c7c71006bd9f2f18f1329ea06a8370a05089fadcb8e368f084f08",
            "0d693ac95bf367c072c3deeef8f9a7063a89dc1dce2cbf3d7539427c7729dfee",
            "2644ccad1fe5ec64e42f1c0848c11c739dfe06e15cf4c734c5e7fae7182eba43",
        ],
    ),
    (
        "implementer",
        &[
            "73597aa475bf715f2e63e02db8c108f65512887b162a030fe154c93feb7600d7",
            "296a928720563cd2db5011c92401ee4fcdbb1b2bd8950d96b347eb82b7440aec",
            "82512b4d88ebb3386e750fe8f28adc1ba735e97e1dd92a2229979690dd7724d6",
            "55906f7bd5f96e4a54e25fa10d8c21a5468df5b9e0efae322e3160d5e924a800",
        ],
    ),
    (
        "reviewer",
        &[
            "62b01f3c317bfa67bc02f94b235a0ae5a4737a6a13e221800adaa7c8590e16a1",
            "f67989722a76930924ab1d25918954c3f014d3afb3031d6abc9a8a24aff4212e",
            "a0ea572d0a7d9c08fbc358586ff28b978e0635965b0548413159905d661872ec",
        ],
    ),
];

/// `loadRolePrompt(role, dir)`: the role's default prompt, read whole and trimmed, or `None` for a
/// role no pack ships one for; a file that cannot be read throws, as `readFileSync` does.
pub fn load_role_prompt(dir: &Path, role: &str) -> Outcome<Option<String>> {
    crate::ported::registry::load_role_prompt(dir, role).map_err(thrown)
}

/// `isUnedited(agent)`: whether these instructions are EO's own words rather than somebody's edit
/// — the placeholder, text that still hashes to the provenance recorded, or, with none recorded,
/// a prompt EO shipped before it kept any.
fn is_unedited(agent: &Value) -> bool {
    let instructions = agent["instructions"].as_str().unwrap_or_default();
    if instructions.starts_with(PLACEHOLDER_PREFIX) {
        return true;
    }
    let hash = prompt_hash(instructions);
    if let Some(recorded) = agent["promptHash"].as_str() {
        return hash == recorded;
    }
    let role = agent["role"].as_str().unwrap_or_default();
    SHIPPED_PROMPT_HASHES
        .iter()
        .find(|(shipped, _)| *shipped == role)
        .is_some_and(|(_, hashes)| hashes.contains(&hash.as_str()))
}

/// `syncRolePrompts(db, dir)`: every unedited prompt brought up to the version this build ships,
/// and provenance recorded where the text is already current; `{ updated, customised }`, the roles
/// brought up and the roles left alone because someone had edited them. A deleted agent is left
/// as it is (EO-350).
pub fn sync_role_prompts(store: &Store, dir: &Path) -> Outcome<Value> {
    let mut updated = Vec::new();
    let mut customised = Vec::new();
    let agents = store.read(crate::core::repo::agents::list_agents)?;
    for agent in agents {
        if !agent["deletedAt"].is_null() {
            continue;
        }
        let role = agent["role"].as_str().unwrap_or_default().to_owned();
        let Some(prompt) = load_role_prompt(dir, &role)? else {
            continue;
        };
        if prompt.is_empty() {
            continue;
        }
        let hash = prompt_hash(&prompt);
        let id = agent["id"].as_str().unwrap_or_default();
        if agent["instructions"].as_str() == Some(prompt.as_str()) {
            if agent["promptHash"].as_str() != Some(hash.as_str()) {
                update_agent_prompt(store, id, &prompt, &hash)?;
            }
            continue;
        }
        if !is_unedited(&agent) {
            customised.push(Value::String(role));
            continue;
        }
        update_agent_prompt(store, id, &prompt, &hash)?;
        updated.push(Value::String(role));
    }
    Ok(serde_json::json!({ "updated": updated, "customised": customised }))
}

/// `updateAgent(db, id, { instructions, promptHash })`: the row's revision moved on with it.
fn update_agent_prompt(store: &Store, id: &str, instructions: &str, hash: &str) -> Outcome<()> {
    let now = store.now();
    store.write(|transaction| {
        transaction.execute(
            "UPDATE agents SET instructions = ?1, prompt_hash = ?2, updated_at = ?3, revision = agents.revision + 1 WHERE agents.id = ?4",
            rusqlite::params![instructions, hash, now, id],
        )?;
        Ok(())
    })
}
