//! The assistant's and a module's scenario chat's channels that stop a turn or remove a chat
//! (rust/W7D.md, S13b): `assist:stop`, `assist:clear`, `assist:send`, `assist:remove`,
//! `assist:removeMany` (`ipc/assistCommands.ts`), `scenario:clear` and `scenario:send`
//! (`ipc/scenarioCommands.ts`), with their registrations' pushes.
//!
//! What is the loop's is here: the run in the chat stopped (`superseded` where the stop is part
//! of something larger, a person's own for Stop), the requests left waiting in the thread
//! dismissed, EO's note saying so (invariant 8), the chat removed with everything filed under it
//! and the trials it was testing drafts on ([`super::removals`]), and the scheduler told. What is
//! the room's is asked of the backend over the link's `call pack.assist.*` and
//! `call pack.scenario.*` (`AssistDoors` and `ScenarioDoors`, answered by `shell/coreLoop.ts`),
//! as the developer pack is: the role's rooms (`roles/assist.ts`, `roles/scenario.ts` — which chat
//! is on show, archiving one, opening one, the board a message is asked from), the refusals of a
//! send, the message posted with its files, its delivery into a running turn (which asks the
//! core's own `steerRun`), and the chat's view (`conversationView`, numbered by the backend's
//! `assistDeltaSeq`, whose deltas the backend still works out: a delta is worked out from the
//! view at the moment of the push it follows). Each door is asked where the TypeScript calls it,
//! with the same arguments, so the two are one sequence.

use serde_json::{Value, json};

use super::checks::Send;
use super::commands::{field, text};
use super::removals::{self, Removal};
use crate::core::store::{Outcome, Thrown, comments, items, runs};
use crate::core::supervisor::seams::LocalFuture;

/// `ASSIST_STEP` (`roles/conversationSteps.ts`): where every assistant chat stands.
pub const ASSIST_STEP: &str = "assist";

/// `TURN_STOPPED_NOTE` (`@eo/core`): what a stopped turn leaves in the thread.
pub const TURN_STOPPED: &str = "Turn stopped.";

/// `NOT_REMOVABLE`: why an id handed to remove a chat was refused.
pub const NOT_REMOVABLE: &str =
    "That is not one of your conversations with the assistant. It may already have been removed.";

impl Removal {
    /// The room's door: answered by the core's own view where it is installed (no backend is
    /// spawned, W8 C8a), asked of the backend otherwise.
    async fn door(&self, kind: &str, method: &str, args: Value) -> Outcome<Value> {
        match super::assist_view::installed() {
            Some(view) => view.door(self, kind, method, args).await,
            None => self.ask_of(kind, method, args).await,
        }
    }
}

/// `listActiveRuns(db).find((run) => run.itemId === itemId)`.
fn active_run_in(removal: &Removal, item_id: &str) -> Outcome<Option<Value>> {
    let runs = runs::list_active_runs(&removal.store)?;
    Ok(runs
        .as_array()
        .and_then(|runs| runs.iter().find(|run| field(run, "itemId") == item_id))
        .cloned())
}

/// `dismissOpenMentionsForComment(db, run.initiationId)` where the run was started by one.
fn dismiss_initiation(removal: &Removal, run: &Value) -> Outcome<()> {
    match field(run, "initiationId") {
        Value::String(initiation) if !initiation.is_empty() => {
            comments::dismiss_open_mentions_for_comment(&removal.store, initiation)
        }
        _ => Ok(()),
    }
}

/// EO's note in a thread: `{ author: engine, kind: note }`, under the run it is about.
fn note(removal: &Removal, item_id: &str, body: &str, run_id: Option<&Value>) -> Outcome<()> {
    let mut input =
        json!({ "itemId": item_id, "author": { "type": "engine" }, "body": body, "kind": "note" });
    if let Some(run_id) = run_id {
        input["runId"] = run_id.clone();
    }
    comments::post_comment(&removal.store, &input).map(|_| ())
}

/// `listMentionsForComment(db, id).some(open, of an agent, and of `agent` where one is named)`.
fn waits_on_agent(removal: &Removal, comment_id: &str, agent: Option<&Value>) -> Outcome<bool> {
    let mentions = comments::list_mentions_for_comment(&removal.store, comment_id)?;
    Ok(mentions.as_array().is_some_and(|mentions| {
        mentions.iter().any(|mention| {
            field(mention, "status") == "open"
                && field(mention, "targetType") == "agent"
                && agent.is_none_or(|agent| field(mention, "targetId") == agent)
        })
    }))
}

/// `assistConversationForWrite(db, conversationId)`: the chat, or the throw for an id that is no
/// chat of the assistant's that may be written to.
fn assist_conversation_for_write(removal: &Removal, conversation_id: &str) -> Outcome<Value> {
    let conversation = removal
        .store
        .read(|connection| items::get_item(connection, conversation_id))?
        .ok_or_else(|| Thrown("That conversation does not exist.".into()))?;
    if field(&conversation, "stepId") != ASSIST_STEP {
        return Err(Thrown("That is not an assist conversation.".into()));
    }
    if !field(&conversation, "archivedAt").is_null() {
        return Err(Thrown("That conversation is closed.".into()));
    }
    Ok(conversation)
}

/// `removableAssist(db, conversationId)`: an assistant chat, live or put away.
fn removable(removal: &Removal, conversation_id: &str) -> Outcome<Option<Value>> {
    let target = removal
        .store
        .read(|connection| items::get_item(connection, conversation_id))?;
    Ok(target.filter(|target| field(target, "stepId") == ASSIST_STEP))
}

// ── assist:stop ─────────────────────────────────────────────────────

/// `stopAssistTurn` (the Stop button, and Escape in the composer). Its `items:changed` for the
/// chat is pushed by the view's door, as the view is answered, so it comes before whatever the
/// stopped run says afterwards, as it did.
pub fn stop(removal: Removal, conversation_id: String) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move { stop_turn(&removal, &conversation_id).await })
}

async fn stop_turn(removal: &Removal, conversation_id: &str) -> Outcome<Value> {
    let conversation = assist_conversation_for_write(removal, conversation_id)?;
    let id = text(field(&conversation, "id"));
    let view = || {
        removal.door(
            "assist",
            "view",
            json!({ "conversationId": id, "announce": { "itemId": conversation_id } }),
        )
    };
    let Some(run) = active_run_in(removal, &id)? else {
        return Ok(json!({ "stopped": false, "conversation": view().await? }));
    };
    let run_id = field(&run, "id").clone();
    let thread = comments::list_comments_for_item(&removal.store, &id)?;
    // Answered already, and only finishing its bookkeeping: nothing is left to stop.
    if thread.iter().any(|comment| {
        field(comment, "runId") == &run_id && field(comment, "authorType") == "agent"
    }) {
        return Ok(json!({ "stopped": false, "conversation": view().await? }));
    }
    dismiss_initiation(removal, &run)?;
    // Every other request to the assistant waiting in the chat too: Stop asks for no next turn.
    let assistant = removal.door("assist", "agentId", json!({})).await?;
    let initiation = field(&run, "initiationId");
    let mut unanswered = 0;
    for comment in &thread {
        let comment_id = field(comment, "id");
        if field(comment, "authorType") != "human" || comment_id == initiation {
            continue;
        }
        if !waits_on_agent(removal, &text(comment_id), Some(&assistant))? {
            continue;
        }
        comments::dismiss_open_mentions_for_comment(&removal.store, &text(comment_id))?;
        unanswered += 1;
    }
    // A person asking for the stop and nothing else.
    removal.supervisor.cancel_run(&text(&run_id), None);
    let body = match unanswered {
        0 => TURN_STOPPED.to_owned(),
        1 => format!(
            "{TURN_STOPPED}\n\nThe message sent while it ran was not answered; send again to ask."
        ),
        many => format!(
            "{TURN_STOPPED}\n\nThe {many} messages sent while it ran were not answered; send again to ask."
        ),
    };
    note(removal, &id, &body, Some(&run_id))?;
    Ok(json!({ "stopped": true, "conversation": view().await? }))
}

// ── assist:clear ────────────────────────────────────────────────────

/// `clearAssist`: the chat on show put away and an empty one left (EO-193), what was asked in it
/// ended and said; its `items:changed` pushed by the view's door, as for Stop.
pub fn clear(removal: Removal) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let live = runs::list_active_runs(&removal.store)?;
        let cleared = removal.door("assist", "clearRoom", json!({})).await?;
        if let Value::String(expired) = field(&cleared, "expiredId") {
            stop_turn_in_put_away(&removal, &live, expired)?;
        }
        removal.supervisor.notify_state_change(None);
        let view = removal
            .door(
                "assist",
                "view",
                json!({ "conversationId": field(&cleared, "conversationId"), "announce": {} }),
            )
            .await?;
        Ok(json!({ "conversation": view }))
    })
}

/// `stopTurnInPutAway`: a turn running in the chat Clear put away cancelled as `superseded`, a
/// message still waiting for one dismissed, and either said in the archived thread.
fn stop_turn_in_put_away(removal: &Removal, live: &Value, archived: &str) -> Outcome<()> {
    let active = live
        .as_array()
        .and_then(|runs| runs.iter().find(|run| field(run, "itemId") == archived));
    let mut waiting = Vec::new();
    for comment in comments::list_comments_for_item(&removal.store, archived)? {
        let comment_id = text(field(&comment, "id"));
        if waits_on_agent(removal, &comment_id, None)? {
            waiting.push(comment_id);
        }
    }
    for comment_id in &waiting {
        comments::dismiss_open_mentions_for_comment(&removal.store, comment_id)?;
    }
    if let Some(active) = active {
        dismiss_initiation(removal, active)?;
        removal
            .supervisor
            .cancel_run(&text(field(active, "id")), Some("superseded"));
        note(
            removal,
            archived,
            "Turn stopped: the thread was cleared.",
            Some(field(active, "id")),
        )?;
    } else if !waiting.is_empty() {
        note(
            removal,
            archived,
            "Not answered: the thread was cleared before a turn started.",
            None,
        )?;
    }
    Ok(())
}

// ── assist:send, scenario:send ──────────────────────────────────────

/// `sendToAssist` (`scenario` false) and `sendToScenario`: the room's refusals and the chat
/// opened, then a running turn cancelled as `superseded` where the person interrupted it, then
/// the message (delivered into a running turn the person did not interrupt, for the assistant),
/// and the scheduler told promptly: a person's send starts its turn on the next tick.
pub fn send(removal: Removal, input: Send, scenario: bool) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let room = if scenario { "scenario" } else { "assist" };
        let attachment_ids = input.attachment_ids.clone().unwrap_or_default();
        let prepare = if scenario {
            json!({
                "moduleId": input.module_id,
                "conversationId": input.conversation_id,
                "body": input.body,
                "attachmentIds": attachment_ids,
            })
        } else {
            json!({
                "page": input.page,
                "conversationId": input.conversation_id,
                "body": input.body,
                "attachmentIds": attachment_ids,
            })
        };
        let sent = removal.door(room, "sendPrepare", prepare).await?;
        let conversation_id = text(field(&sent, "conversationId"));
        let active = active_run_in(&removal, &conversation_id)?;
        if input.interrupt
            && let Some(run) = &active
        {
            dismiss_initiation(&removal, run)?;
            // The first half of sending: the message is what starts the next turn (EO-175).
            removal
                .supervisor
                .cancel_run(&text(field(run, "id")), Some("superseded"));
        }
        let post = if scenario {
            json!({
                "conversationId": conversation_id,
                "body": input.body,
                "attachmentIds": attachment_ids,
                "agentId": field(&sent, "agentId"),
            })
        } else {
            json!({
                "conversationId": conversation_id,
                "commentId": field(&sent, "commentId"),
                "body": input.body,
                "attachmentIds": attachment_ids,
                "agentId": field(&sent, "agentId"),
                "deliver": active.is_some() && !input.interrupt,
            })
        };
        let posted = removal.door(room, "sendPost", post).await?;
        removal.supervisor.notify_state_change(Some(true));
        let view = removal
            .door(room, "view", json!({ "conversationId": conversation_id }))
            .await?;
        Ok(if scenario {
            json!({ "conversation": view })
        } else {
            json!({ "conversation": view, "delivery": field(&posted, "delivery") })
        })
    })
}

// ── assist:remove, assist:removeMany ────────────────────────────────

/// `removeAssist` (EO-390): an assistant chat removed for good, and an empty one left on show
/// where it was the one on show; refused, touching nothing, for an id that is no chat of the
/// assistant's. With its registration's push, which a refusal makes too.
pub fn remove(removal: Removal, conversation_id: String) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let answer = match removable(&removal, &conversation_id)? {
            None => json!({ "removed": false, "problem": NOT_REMOVABLE }),
            Some(target) => {
                let target_id = text(field(&target, "id"));
                let shown = removal.door("assist", "shownId", json!({})).await?;
                removals::delete_conversation_item(&removal, &target_id).await?;
                if shown == target_id.as_str() {
                    let fresh = removal.door("assist", "freshView", json!({})).await?;
                    json!({ "removed": true, "conversation": fresh })
                } else {
                    json!({ "removed": true, "conversation": null })
                }
            }
        };
        removal.store.push("items:changed", json!({}));
        Ok(answer)
    })
}

/// `removeManyAssist` (EO-442): each id removed as one is, or refused on its own; which chat was
/// on show read once, before anything goes, and exactly one empty chat left where it went.
pub fn remove_many(removal: Removal, conversation_ids: Vec<String>) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let shown = removal.door("assist", "shownId", json!({})).await?;
        let mut removed: Vec<String> = Vec::new();
        let mut refused = Vec::new();
        let mut seen: Vec<&String> = Vec::new();
        for conversation_id in &conversation_ids {
            if seen.contains(&conversation_id) {
                continue;
            }
            seen.push(conversation_id);
            if removable(&removal, conversation_id)?.is_none() {
                refused
                    .push(json!({ "conversationId": conversation_id, "problem": NOT_REMOVABLE }));
                continue;
            }
            removals::delete_conversation_item(&removal, conversation_id).await?;
            removed.push(conversation_id.clone());
        }
        let shown_removed = shown
            .as_str()
            .is_some_and(|shown| removed.iter().any(|id| id == shown));
        let conversation = if shown_removed {
            removal.door("assist", "freshView", json!({})).await?
        } else {
            Value::Null
        };
        removal.store.push("items:changed", json!({}));
        Ok(json!({ "removed": removed, "refused": refused, "conversation": conversation }))
    })
}

// ── scenario:clear ──────────────────────────────────────────────────

/// `clearScenario`: the module's thread put away and an empty one left, a turn running in it
/// cancelled as `superseded` with the request that started it dismissed and EO's note saying so.
pub fn clear_scenario(removal: Removal, module_id: String) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let live = runs::list_active_runs(&removal.store)?;
        let cleared = removal
            .door("scenario", "clearRoom", json!({ "moduleId": module_id }))
            .await?;
        if let Value::String(archived) = field(&cleared, "archivedId")
            && let Some(active) = live.as_array().and_then(|runs| {
                runs.iter()
                    .find(|run| field(run, "itemId") == archived.as_str())
            })
        {
            dismiss_initiation(&removal, active)?;
            removal
                .supervisor
                .cancel_run(&text(field(active, "id")), Some("superseded"));
            note(
                &removal,
                archived,
                "Turn stopped: the thread was cleared.",
                Some(field(active, "id")),
            )?;
        }
        removal.supervisor.notify_state_change(None);
        let view = removal
            .door(
                "scenario",
                "view",
                json!({ "conversationId": field(&cleared, "conversationId") }),
            )
            .await?;
        Ok(json!({ "conversation": view }))
    })
}
