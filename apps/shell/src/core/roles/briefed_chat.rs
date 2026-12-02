//! `briefedChat.ts` (rust/W7D.md, S11): a new assistant chat EO starts with a brief of its own —
//! Fix with assistant on a held template update (EO-533), and the end of first run for a template
//! with no job (EO-664).
//!
//! The brief is the chat's first message, posted by EO. Where it asks an agent, the mention is
//! what dispatches the first turn — the path a person's message takes, with nobody typing. The
//! pipeline is pinned to the brief first (`recordAssistBoard`), because the mention is what wakes
//! the supervisor and a turn dispatched before the board is written would have no pipeline to
//! raise anything against.
//!
//! Not a transaction of its own: each caller writes something beside it that must land with it,
//! and wraps both. Nothing here shows the chat or wakes the engine; the caller does both.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, comments};

use super::assist::{open_assist_conversation, record_assist_board};

/// `openBriefedChat(db, { projectId, pipelineId, brief, asking })`: the chat, as it stands once
/// its brief is posted.
pub fn open_briefed_chat(
    store: &Store,
    project_id: Option<&str>,
    pipeline_id: &str,
    brief: &str,
    asking: Option<&str>,
) -> Outcome<Value> {
    let started = open_assist_conversation(store, project_id)?;
    let brief_id = store.new_id();
    let pinned = record_assist_board(store, &started, &brief_id, Some(pipeline_id))?;
    let pinned_id = pinned["id"].as_str().unwrap_or_default().to_owned();
    let mentions = match asking {
        None => json!([]),
        Some(agent_id) => json!([{ "type": "agent", "agentId": agent_id }]),
    };
    comments::post_comment(
        store,
        &json!({
            "id": brief_id,
            "itemId": pinned_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": brief,
            "mentions": mentions,
            "parseBodyMentions": false,
        }),
    )?;
    // `getItem(db, pinned.id) ?? pinned`.
    Ok(super::assist::conversation(store, &pinned_id).unwrap_or(pinned))
}
