//! The assistant's presses (rust/W8.md, C8b): what a person does to a chat besides sending to it,
//! answered where its view is (`assist_view`), so only where no backend is spawned.
//!
//! - `assist:prewarm` — `prewarmAssist`: the backend for the turn a person is typing started
//!   (`AgentProvider.prewarm`), for a live assistant chat with the system agent there to answer.
//! - `assist:suggestionUsed` — `recordSuggestedReplyUseCommand` (EO-895): what the person did with
//!   a suggested reply, recorded once and in order (`recordSuggestedReplyUse`), only for one the
//!   supervisor passed on to the chat after that run (`suggestedReplyMade`).
//! - `assist:approveDesign` — `approveTrialDesign` (EO-587): the trial, its grants, its design,
//!   its first round with its test items and plan, made in one transaction (`core::trials::
//!   design`), then the design it replaces discarded through the item-delete path.
//!
//! Each with its registration's push. What the TypeScript's handlers ask of the engine is the
//! running supervisor's ([`LiveSupervisor`]).

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::assist_view::AssistView;
use super::checks::Checked;
use super::commands::{field, text};
use super::comments::with_deps;
use super::live::LiveSupervisor;
use crate::core::roles::architect::architect_agent;
use crate::core::roles::prompts::ASSIST_STEP;
use crate::core::store::{Outcome, Store, Thrown, items, runs};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::trials::design;
use crate::ported::{expected, object, ok, refused};

/// The presses answered here, where the view is installed.
pub const CHANNELS: [&str; 3] = [
    "assist:prewarm",
    "assist:suggestionUsed",
    "assist:approveDesign",
];

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// One of [`CHANNELS`], in the `IpcResult` envelope.
pub fn answer(view: &Rc<AssistView>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
    let channel = channel.to_owned();
    let store = view.store_rc();
    let supervisor = view.supervisor_rc();
    let checked: Checked<LocalFuture<Outcome<Value>>> = match channel.as_str() {
        "assist:prewarm" => one_string(payload, "conversationId")
            .map(|id| Box::pin(prewarm(store, supervisor, id)) as LocalFuture<Outcome<Value>>),
        "assist:suggestionUsed" => suggestion_use(payload).map(|input| {
            Box::pin(std::future::ready(record_suggestion_use(
                &store,
                supervisor.as_ref(),
                &input,
            ))) as LocalFuture<Outcome<Value>>
        }),
        "assist:approveDesign" => two_strings(payload, "conversationId", "messageId").map(
            |(conversation_id, message_id)| {
                Box::pin(approve_design(Rc::clone(view), conversation_id, message_id))
                    as LocalFuture<Outcome<Value>>
            },
        ),
        other => {
            let other = other.to_owned();
            let refusal = Thrown(format!(
                "the core's assistant presses do not answer {other}"
            ));
            Ok(Box::pin(std::future::ready(Err(refusal))) as LocalFuture<Outcome<Value>>)
        }
    };
    Box::pin(async move {
        match checked {
            Err(issues) => refused(&channel, issues),
            Ok(answering) => match answering.await {
                Ok(data) => ok(data),
                Err(Thrown(error)) => internal_error(&channel, &error),
            },
        }
    })
}

// ── Payloads ────────────────────────────────────────────────────────

/// `z.object({ <key>: z.string() })`.
fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    match fields.get(key) {
        Some(Value::String(value)) => Ok(value.clone()),
        other => Err(vec![expected("string", other)]),
    }
}

/// `z.object({ <first>: z.string(), <second>: z.string() })`.
fn two_strings(payload: Option<&Value>, first: &str, second: &str) -> Checked<(String, String)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let mut read = |key: &str| match fields.get(key) {
        Some(Value::String(value)) => value.clone(),
        other => {
            issues.push(expected("string", other));
            String::new()
        }
    };
    let pair = (read(first), read(second));
    if issues.is_empty() {
        Ok(pair)
    } else {
        Err(issues)
    }
}

/// `SuggestedReplyUseSchema`: a discriminated union on `action`, each variant's own keys kept.
fn suggestion_use(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let action = fields.get("action").and_then(Value::as_str);
    let Some(action @ ("shown" | "accepted" | "sent" | "dismissed")) = action else {
        return Err(vec![
            "Invalid discriminator value. Expected 'shown' | 'accepted' | 'sent' | 'dismissed'"
                .into(),
        ]);
    };
    let mut issues = Vec::new();
    let mut kept = Map::new();
    for key in ["conversationId", "runId"] {
        match fields.get(key) {
            Some(Value::String(value)) => {
                kept.insert(key.into(), Value::String(value.clone()));
            }
            other => issues.push(expected("string", other)),
        }
    }
    kept.insert("action".into(), Value::String(action.into()));
    match action {
        "sent" => match fields.get("edited") {
            Some(Value::Bool(edited)) => {
                kept.insert("edited".into(), Value::Bool(*edited));
            }
            other => issues.push(expected("boolean", other)),
        },
        "dismissed" => match fields.get("by").and_then(Value::as_str) {
            Some(by @ ("typed_over" | "newer_turn" | "left")) => {
                kept.insert("by".into(), Value::String(by.into()));
            }
            _ => issues.push(
                "Invalid option: expected one of \"typed_over\"|\"newer_turn\"|\"left\"".into(),
            ),
        },
        _ => {}
    }
    if issues.is_empty() {
        Ok(Value::Object(kept))
    } else {
        Err(issues)
    }
}

// ── assist:prewarm ──────────────────────────────────────────────────

/// `prewarmAssist(db, engine, input)`: only for a live assistant chat with the system agent there,
/// since a message typed during a turn goes into that turn and there is nothing to warm.
async fn prewarm(
    store: Rc<Store>,
    supervisor: Rc<dyn LiveSupervisor>,
    conversation_id: String,
) -> Outcome<Value> {
    let conversation = store.read(|connection| items::get_item(connection, &conversation_id))?;
    let agent = architect_agent(&store)?;
    let (Some(conversation), Some(agent)) = (conversation, agent) else {
        return Ok(json!({ "warming": false }));
    };
    if field(&conversation, "stepId") != ASSIST_STEP
        || !field(&conversation, "archivedAt").is_null()
    {
        return Ok(json!({ "warming": false }));
    }
    let warming = supervisor
        .prewarm_conversation(
            &text(field(&conversation, "id")),
            &text(field(&agent, "id")),
        )
        .await
        .map_err(Thrown)?;
    Ok(json!({ "warming": warming }))
}

// ── assist:suggestionUsed ───────────────────────────────────────────

/// What must already be recorded of a suggestion for an action to be, and what must not
/// (`ORDER`, `suggestedReplyUsesRepo.ts`).
fn order(action: &str) -> (Option<&'static str>, &'static [&'static str]) {
    match action {
        "accepted" => (Some("shown"), &["dismissed"]),
        "sent" => (Some("accepted"), &[]),
        "dismissed" => (Some("shown"), &["accepted"]),
        _ => (None, &[]),
    }
}

/// `recordSuggestedReplyUseCommand(db, engine, input)`: the engine asked first, whatever else is
/// true, then the run read and the use recorded.
fn record_suggestion_use(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    input: &Value,
) -> Outcome<Value> {
    let conversation_id = text(field(input, "conversationId"));
    let run_id = text(field(input, "runId"));
    if !supervisor.suggested_reply_made(&conversation_id, &run_id) {
        return Ok(json!({ "recorded": false }));
    }
    let run = runs::get_run(store, &run_id)?;
    let Some(run) = run.filter(|run| text(field(run, "itemId")) == conversation_id) else {
        return Ok(json!({ "recorded": false }));
    };
    let run_id = text(field(&run, "id"));
    let action = text(field(input, "action"));
    let edited = match field(input, "edited") {
        Value::Bool(edited) if action == "sent" => Some(*edited),
        _ => None,
    };
    let by = (action == "dismissed").then(|| text(field(input, "by")));
    let id = store.new_id();
    let at = store.now();
    let recorded = store.write(|connection| {
        let mut statement = connection
            .prepare("SELECT action FROM suggested_reply_uses WHERE suggested_reply_uses.run_id = ?1")?;
        let done: Vec<String> = statement
            .query_map([&run_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>()?;
        let (after, never) = order(&action);
        let has = |wanted: &str| done.iter().any(|action| action == wanted);
        if has(&action)
            || after.is_some_and(|after| !has(after))
            || never.iter().any(|never| has(never))
        {
            return Ok(false);
        }
        let changes = connection.execute(
            "INSERT INTO suggested_reply_uses (id, run_id, action, edited, dismissed_by, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (run_id, action) DO NOTHING",
            rusqlite::params![id, run_id, action, edited, by, at],
        )?;
        Ok(changes > 0)
    })?;
    Ok(json!({ "recorded": recorded }))
}

// ── assist:approveDesign ────────────────────────────────────────────

/// `approveTrialDesign(db, { engine, attachmentStorage }, input, { onTheRecord: false })` and its
/// registration's push: the trial made in one transaction (`core::trials::design`), then the
/// design it replaces discarded through the item-delete path (`core.channels.discardTrial`, where
/// the core holds the channels), then the note and the engine told.
async fn approve_design(
    view: Rc<AssistView>,
    conversation_id: String,
    message_id: String,
) -> Outcome<Value> {
    let store = view.store_rc();
    let supervisor = view.supervisor_rc();
    let notified = || supervisor.notify_state_change(None);
    let approved = with_deps(&store, supervisor.as_ref(), |deps| {
        design::approve_trial_design(deps, &notified, &conversation_id, &message_id, false)
    })?;
    let approved = match approved {
        Ok(approved) => approved,
        Err(problem) => return Ok(design::refused_design(&problem)),
    };
    let mut problems = Vec::new();
    if let Some(earlier) = &approved.earlier {
        match view.core() {
            None => problems.push(
                "The design it replaces is still under test, and could not be discarded here. Discard it from the conversation."
                    .to_owned(),
            ),
            Some(core) => {
                let discarded = core
                    .call("core.channels.discardTrial", json!({ "trialPipelineId": earlier }))
                    .await
                    .map_err(Thrown)?;
                if discarded.get("ok") != Some(&Value::Bool(true)) {
                    problems.push(format!(
                        "The design it replaces could not be discarded: {}",
                        text(field(&discarded, "problem"))
                    ));
                }
            }
        }
    }
    let answer = design::post_design_approved(&store, &approved, &problems)?;
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({}));
    Ok(answer)
}
