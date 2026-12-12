//! The buttons on a chat's cards (rust/W8.md, LA-3: the rest of C8b's presses), answered where
//! the chat's view is (`assist_view`), so only where no backend is spawned, as C8b's first three.
//!
//! - `assist:answer` and `scenario:answer` — `answerAssistQuestions`/`answerScenarioQuestions`
//!   over `answerQuestionBatch` (`conversationTurns.ts`): the newest batch's answers posted in
//!   the order the questions were asked, the last one mentioning the system agent so the turn
//!   starts once, on the next tick.
//! - `assist:approve` — `approveAssistProposalThroughRecord`: the room's refusals for a card that
//!   is not work to create, then `approveWorkProposalThroughRecord` (`applyDiscussionProposal`,
//!   or a reorder of an item the organisation's record holds asked of the record), the comment
//!   under the card, the conversation's `from-discussion` job and its occurrences, the pushes.
//! - `assist:applyChange` and `scenario:apply` — `applyAssistModuleChangeCommand` and
//!   `applyScenarioChangeCommand`: newest wins, the module saved, the note under the card, the
//!   module's tests scheduled on the core's runner (`core.channels.scheduleModuleTests`, the one
//!   queue `modules:*` use), `config:changed`.
//! - `assist:proposal` — `readAssistProposal`: a work card at full length.
//!
//! What the TypeScript's handlers ask of the engine is the running supervisor's
//! ([`super::live::LiveSupervisor`]). A proposal filing into a pipeline whose entry rules run a
//! module is judged at the creation door as `work:submitItem` is (`withModuleEntryChecks(db,
//! "creation", …)`, [`super::making::door::with_creation_checks`]), on the module host module
//! steps run on (W8 LB-3); where this core runs no supervisor, the door answers as a door with no
//! host does.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::assist_view::AssistView;
use super::checks::{Checked, done, nullable_string, string};
use super::commands::{field, text};
use super::comments::with_deps;
use crate::core::roles::architect::architect_agent;
use crate::core::roles::assist_cards::assist_cards_of;
use crate::core::roles::assist_drafts::{
    apply_assist_module_change, assist_module_card_slug, is_assist_draft_card,
    is_assist_module_change_card,
};
use crate::core::roles::conversation_view::{Kind, answerable_question_ids, approvable_ids};
use crate::core::roles::discussion_cards::describe_proposal;
use crate::core::roles::discussion_proposals::{
    apply_discussion_proposal, proposal_of_comment, reorder_on_the_record,
};
use crate::core::roles::module_change::applied_change_note;
use crate::core::roles::prompts::{ASSIST_STEP, SCENARIO_STEP};
use crate::core::roles::proposal::PROPOSAL_KIND;
use crate::core::roles::scenario::apply_scenario_change;
use crate::core::store::{Outcome, Store, Thrown, comments, items};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{expected, object, ok, refused};

/// The presses answered here, where the view is installed.
pub const CHANNELS: [&str; 6] = [
    "assist:answer",
    "assist:approve",
    "assist:applyChange",
    "assist:proposal",
    "scenario:answer",
    "scenario:apply",
];

/// `SKIPPED_ANSWER` (`roles/discussion.ts`): what a skipped question is answered with.
pub const SKIPPED_ANSWER: &str =
    "_Skipped — no preference; decide it yourself and say what you assumed._";

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// One of [`CHANNELS`], in the `IpcResult` envelope.
pub fn answer(view: &Rc<AssistView>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
    let channel = channel.to_owned();
    let view = Rc::clone(view);
    let checked: Checked<Input> = match channel.as_str() {
        "assist:answer" | "scenario:answer" => answers(payload).map(Input::Answers),
        "assist:approve" => approval(payload).map(Input::Approve),
        "assist:applyChange" | "scenario:apply" => {
            two_strings(payload, "conversationId", "messageId").map(|(conversation, message)| {
                Input::Card {
                    conversation,
                    message,
                }
            })
        }
        "assist:proposal" => one_string(payload, "messageId").map(Input::Message),
        other => Ok(Input::Unknown(other.to_owned())),
    };
    Box::pin(async move {
        let input = match checked {
            Err(issues) => return refused(&channel, issues),
            Ok(input) => input,
        };
        let answered = match (channel.as_str(), input) {
            ("assist:answer", Input::Answers(input)) => {
                answer_questions(&view, Room::Assist, &input)
            }
            ("scenario:answer", Input::Answers(input)) => {
                answer_questions(&view, Room::Scenario, &input)
            }
            ("assist:approve", Input::Approve(input)) => approve(&view, input).await,
            (
                "assist:applyChange",
                Input::Card {
                    conversation,
                    message,
                },
            ) => apply_change(&view, Room::Assist, &conversation, &message).await,
            (
                "scenario:apply",
                Input::Card {
                    conversation,
                    message,
                },
            ) => apply_change(&view, Room::Scenario, &conversation, &message).await,
            ("assist:proposal", Input::Message(message)) => read_proposal(&view, &message),
            (_, Input::Unknown(other)) => Err(Thrown(format!(
                "the core's assistant cards do not answer {other}"
            ))),
            _ => Err(Thrown(format!("{channel} was checked as another channel"))),
        };
        match answered {
            Ok(data) => ok(data),
            Err(Thrown(error)) => internal_error(&channel, &error),
        }
    })
}

// ── Payloads ────────────────────────────────────────────────────────

/// A payload as the contract parses it, for the handler it goes to.
enum Input {
    Answers(Answers),
    Approve(Approval),
    Card {
        conversation: String,
        message: String,
    },
    Message(String),
    Unknown(String),
}

/// `{ conversationId, answers: [{ questionId, answer }] }`.
struct Answers {
    conversation_id: String,
    answers: Vec<(String, Option<String>)>,
}

/// `{ conversationId, messageId, addedFields? }`.
struct Approval {
    conversation_id: String,
    message_id: String,
    added_fields: Vec<Value>,
}

/// `z.object({ <key>: z.string() })`.
fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let value = string(fields, key, &mut issues);
    done(value, issues)
}

/// `z.object({ <first>: z.string(), <second>: z.string() })`.
fn two_strings(payload: Option<&Value>, first: &str, second: &str) -> Checked<(String, String)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let one = string(fields, first, &mut issues);
    let two = string(fields, second, &mut issues);
    done(one.zip(two), issues)
}

/// `{ conversationId: z.string(), answers: z.array(z.object({ questionId: z.string(), answer:
/// z.string().nullable() })).min(1).max(6) }`: the elements first, then the length, as zod 4
/// checks an array.
fn answers(payload: Option<&Value>) -> Checked<Answers> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conversation_id = string(fields, "conversationId", &mut issues);
    let answers = match fields.get("answers") {
        Some(Value::Array(entries)) => {
            let before = issues.len();
            let mut read = Vec::new();
            for entry in entries {
                let Value::Object(entry) = entry else {
                    issues.push(expected("object", Some(entry)));
                    continue;
                };
                let question = string(entry, "questionId", &mut issues);
                let answer = nullable_string(entry, "answer", &mut issues);
                if let (Some(question), Some(answer)) = (question, answer) {
                    read.push((question, answer));
                }
            }
            if issues.len() == before {
                if entries.is_empty() {
                    issues.push("Too small: expected array to have >=1 items".into());
                } else if entries.len() > 6 {
                    issues.push("Too big: expected array to have <=6 items".into());
                }
            }
            Some(read)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let checked = conversation_id
        .zip(answers)
        .map(|(conversation_id, answers)| Answers {
            conversation_id,
            answers,
        });
    done(checked, issues)
}

/// `addedFields: z.array(z.object({ row: z.number().int().nonnegative(), values:
/// z.record(z.string().min(1), z.unknown()) })).optional()`, beside the two ids.
fn approval(payload: Option<&Value>) -> Checked<Approval> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conversation_id = string(fields, "conversationId", &mut issues);
    let message_id = string(fields, "messageId", &mut issues);
    let added_fields = match fields.get("addedFields") {
        None => Some(Vec::new()),
        Some(Value::Array(entries)) => {
            let mut kept = Vec::new();
            for entry in entries {
                let Value::Object(entry) = entry else {
                    issues.push(expected("object", Some(entry)));
                    continue;
                };
                let row = match entry.get("row") {
                    Some(Value::Number(row)) => match row.as_f64() {
                        Some(number) if number.fract() != 0.0 => {
                            issues.push("Invalid input: expected int, received number".into());
                            None
                        }
                        Some(number) if number < 0.0 => {
                            issues.push("Too small: expected number to be >=0".into());
                            None
                        }
                        _ => Some(Value::Number(row.clone())),
                    },
                    other => {
                        issues.push(expected("number", other));
                        None
                    }
                };
                let values = match entry.get("values") {
                    Some(Value::Object(values)) => {
                        let mut kept = Map::new();
                        for (key, value) in values {
                            if key.is_empty() {
                                issues.push("Invalid key in record".into());
                                continue;
                            }
                            kept.insert(key.clone(), value.clone());
                        }
                        Some(Value::Object(kept))
                    }
                    other => {
                        issues.push(expected("record", other));
                        None
                    }
                };
                if let (Some(row), Some(values)) = (row, values) {
                    kept.push(json!({ "row": row, "values": values }));
                }
            }
            Some(kept)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let checked = (|| {
        Some(Approval {
            conversation_id: conversation_id?,
            message_id: message_id?,
            added_fields: added_fields?,
        })
    })();
    done(checked, issues)
}

// ── The rooms ───────────────────────────────────────────────────────

/// Which room a press is in: the assistant's chat, or a module's scenario chat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    Assist,
    Scenario,
}

impl Room {
    fn kind(self) -> Kind {
        match self {
            Room::Assist => Kind::Assist,
            Room::Scenario => Kind::Scenario,
        }
    }

    /// `toView(db, conversation)` of the room's handlers.
    fn view(self, view: &AssistView, conversation: &Value) -> Outcome<Value> {
        match self {
            Room::Assist => view.assist_view_of(conversation),
            Room::Scenario => view.scenario_view_of(conversation),
        }
    }

    /// `assistConversationForWrite`/`scenarioConversationForWrite`: the room's own live chat, or
    /// the throw the panel shows.
    fn conversation_for_write(self, store: &Store, conversation_id: &str) -> Outcome<Value> {
        let (step, which) = match self {
            Room::Assist => (ASSIST_STEP, "an assist"),
            Room::Scenario => (SCENARIO_STEP, "a scenario"),
        };
        let Some(conversation) = item(store, conversation_id)? else {
            return Err(Thrown("That conversation does not exist.".into()));
        };
        if field(&conversation, "stepId") != step {
            return Err(Thrown(format!("That is not {which} conversation.")));
        }
        if !field(&conversation, "archivedAt").is_null() {
            return Err(Thrown("That conversation is closed.".into()));
        }
        Ok(conversation)
    }

    /// The room's view of the chat as it now is (`getItem(db, id) ?? conversation`).
    fn fresh_view(self, view: &AssistView, conversation: &Value) -> Outcome<Value> {
        let now = item(view.store(), &id_of(conversation))?;
        self.view(view, now.as_ref().unwrap_or(conversation))
    }
}

fn item(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| items::get_item(connection, id))
}

fn id_of(value: &Value) -> String {
    text(field(value, "id"))
}

/// The view's answer with `conversation` added, as the handlers spread it.
fn with_conversation(mut answer: Value, conversation: Value) -> Value {
    if let Value::Object(fields) = &mut answer {
        fields.insert("conversation".into(), conversation);
    }
    answer
}

// ── assist:answer, scenario:answer ──────────────────────────────────

/// `answerAssistQuestions`/`answerScenarioQuestions`: the room's chat, its agent, then
/// `answerQuestionBatch`, then the chat as it now is.
fn answer_questions(view: &AssistView, room: Room, input: &Answers) -> Outcome<Value> {
    let store = view.store();
    let conversation = room.conversation_for_write(store, &input.conversation_id)?;
    let Some(agent) = architect_agent(store)? else {
        return Err(Thrown("There is no enabled system agent to answer.".into()));
    };
    let batch = answer_question_batch(view, &conversation, &id_of(&agent), &input.answers)?;
    let conversation = room.fresh_view(view, &conversation)?;
    Ok(with_conversation(batch, conversation))
}

/// `answerQuestionBatch(db, engine, conversation, agent, answers)`: the answers given to the
/// newest batch, posted in the order the questions were asked, the last one mentioning the agent.
fn answer_question_batch(
    view: &AssistView,
    conversation: &Value,
    agent_id: &str,
    answers: &[(String, Option<String>)],
) -> Outcome<Value> {
    let store = view.store();
    let answerable = with_deps(store, view.supervisor(), |deps| {
        answerable_question_ids(deps, conversation, None)
    })?;
    let mut asked: Vec<Value> = comments::list_comments_for_item(store, &id_of(conversation))?
        .into_iter()
        .filter(|comment| answerable.contains(&id_of(comment)))
        .collect();
    asked.sort_by(|a, b| {
        let at = |comment: &Value| field(comment, "createdAt").as_f64().unwrap_or(0.0);
        at(a)
            .partial_cmp(&at(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                if id_of(a) < id_of(b) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            })
    });
    let pending: Vec<(Value, Option<String>)> = asked
        .into_iter()
        .filter_map(|question| {
            answers
                .iter()
                .find(|(asked, _)| *asked == id_of(&question))
                .map(|(_, answer)| (question, answer.clone()))
        })
        .collect();
    if pending.is_empty() {
        return Ok(json!({
            "answered": 0,
            "problem": "Those questions have already been answered or replaced by a newer turn. Read the latest message and answer that instead.",
        }));
    }
    let last = pending.len() - 1;
    for (index, (question, answer)) in pending.iter().enumerate() {
        let trimmed = answer
            .as_deref()
            .map(crate::ported::js_trim)
            .unwrap_or_default();
        let mut input = json!({
            "id": store.new_id(),
            "itemId": field(conversation, "id"),
            "author": { "type": "human" },
            "parentId": field(question, "id"),
            "body": if trimmed.is_empty() { SKIPPED_ANSWER } else { trimmed },
        });
        if index == last {
            input["mentions"] = json!([{ "type": "agent", "agentId": agent_id }]);
        }
        comments::post_comment(store, &input)?;
    }
    view.supervisor().notify_state_change(Some(true));
    Ok(json!({ "answered": pending.len(), "problem": null }))
}

// ── assist:approve ──────────────────────────────────────────────────

/// `refusedApproval(db, conversation, problem)`.
fn refused_approval(view: &AssistView, conversation: &Value, problem: &str) -> Outcome<Value> {
    Ok(json!({
        "applied": false,
        "problem": problem,
        "createdKeys": [],
        "changedKeys": [],
        "conversation": view.assist_view_of(conversation)?,
    }))
}

/// `assistApprovalRefusal(db, conversation, messageId)`: why this card may not be approved here.
fn approval_refusal(
    view: &AssistView,
    conversation: &Value,
    message_id: &str,
) -> Outcome<Option<&'static str>> {
    let store = view.store();
    with_deps(store, view.supervisor(), |deps| {
        if !approvable_ids(deps, conversation, Kind::Assist, None)?.contains(message_id) {
            return Ok(Some(
                "That proposal has been superseded or already applied. Read the newest one and approve that instead.",
            ));
        }
        if is_assist_draft_card(deps, &id_of(conversation), message_id, None)? {
            return Ok(Some(
                "That card is a pipeline draft. Publish it rather than approving it — it changes the pipeline, not the work in it.",
            ));
        }
        let card = comments::list_comments_for_item(store, &id_of(conversation))?
            .into_iter()
            .find(|comment| id_of(comment) == message_id);
        let Some(card) = card else {
            return Ok(None);
        };
        if assist_module_card_slug(deps, conversation, &card, None)?.is_some() {
            return Ok(Some(
                "That card is a module. Approve it with the Approve button on the card, or in Settings → Modules — approving runs its tests.",
            ));
        }
        if is_assist_module_change_card(deps, conversation, &card, None)? {
            return Ok(Some(
                "That card is a change to a module. Apply it with the Apply change button on the card.",
            ));
        }
        if !assist_cards_of(deps, conversation, &card, None)?.is_empty() {
            return Ok(Some(
                "That card is not work to create. Press the button on the card itself in the chat.",
            ));
        }
        Ok(None)
    })
}

/// `approveAssistProposalThroughRecord(db, engine, record, input)`.
async fn approve(view: &Rc<AssistView>, input: Approval) -> Outcome<Value> {
    let store = view.store_rc();
    let conversation = Room::Assist.conversation_for_write(&store, &input.conversation_id)?;
    if let Some(problem) = approval_refusal(view, &conversation, &input.message_id)? {
        return refused_approval(view, &conversation, problem);
    }
    let applied = approve_work_proposal(view, &conversation, &input).await?;
    let conversation = Room::Assist.fresh_view(view, &conversation)?;
    Ok(with_conversation(applied, conversation))
}

/// `approveWorkProposalThroughRecord(db, engine, record, conversation, proposalCommentId,
/// undefined, addedValues)`: a reorder of an item the organisation's record holds asked of the
/// record, every other card applied here; then `settleApproval`.
async fn approve_work_proposal(
    view: &Rc<AssistView>,
    conversation: &Value,
    input: &Approval,
) -> Outcome<Value> {
    let store = view.store_rc();
    let held = reorder_on_the_record(&store, conversation, &input.message_id)?;
    let applied = match held {
        None => {
            // A door that can wait for a module entry rule (EO-736): the proposal is applied
            // whole, or refused before its first row, until each item it creates has its verdict.
            let checker = crate::core::supervisor::install::installed().and_then(|supervisor| {
                crate::core::supervisor::module_steps::creation_checker(&supervisor)
            });
            super::making::door::with_creation_checks(checker.as_ref(), || {
                with_deps(&store, view.supervisor(), |deps| {
                    let warn = |item: &Value, dependency: &Value, step_id: &str| {
                        crate::pack::reached_gate_warning(&store, item, dependency, step_id)
                    };
                    apply_discussion_proposal(
                        deps,
                        &warn,
                        conversation,
                        &input.message_id,
                        None,
                        None,
                        &input.added_fields,
                    )
                })
            })
            .await?
        }
        Some(held) => {
            let item = field(&held, "item").clone();
            let proposal = field(&held, "proposal");
            let Some(record) = crate::core::record::device_record::installed() else {
                return Err(Thrown(
                    "an item the organisation's record holds, with no record to ask".into(),
                ));
            };
            let request = json!({
                "itemId": field(&item, "id"),
                "add": field(proposal, "add_depends_on"),
                "remove": field(proposal, "remove_depends_on"),
                "by": local_person_name(&store)?,
                "why": field(proposal, "why"),
            });
            let answer = record.change_dependencies(&request).await?;
            if field(&answer, "ok") == &Value::Bool(true) {
                let now = item_of(&store, &id_of(&item))?.unwrap_or(item);
                json!({ "ok": true, "created": [], "changed": [now] })
            } else {
                json!({ "ok": false, "reason": field(&answer, "problem") })
            }
        }
    };
    settle_approval(view, conversation, &input.message_id, &applied)
}

fn item_of(store: &Store, id: &str) -> Outcome<Option<Value>> {
    item(store, id)
}

/// `localPerson(db).name`.
fn local_person_name(store: &Store) -> Outcome<Value> {
    let person = super::moves::local_person_id(store)?;
    store.read(|connection| {
        let name = connection
            .query_row("SELECT name FROM people WHERE id = ?1", [&person], |row| {
                row.get::<_, Option<String>>(0)
            })
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })?;
        Ok(name.flatten().map_or(Value::Null, Value::String))
    })
}

/// `approvalNote(applied)` (`ipc/approvalNote.ts`).
fn approval_note(applied: &Value) -> String {
    let keys = |key: &str| -> Vec<String> {
        field(applied, key)
            .as_array()
            .map(|items| items.iter().map(|item| text(field(item, "key"))).collect())
            .unwrap_or_default()
    };
    let created = keys("created");
    let changed = keys("changed");
    let mut parts = Vec::new();
    if !created.is_empty() {
        parts.push(format!("Created {}.", created.join(", ")));
    }
    if !changed.is_empty() {
        parts.push(format!("Updated {}.", changed.join(", ")));
    }
    let note = if parts.is_empty() {
        "Approved.".to_owned()
    } else {
        format!("Approved. {}", parts.join(" "))
    };
    let warnings: Vec<String> = field(applied, "warnings")
        .as_array()
        .map(|warnings| warnings.iter().map(text).collect())
        .unwrap_or_default();
    if warnings.is_empty() {
        return note;
    }
    let mut lines = vec![note, String::new()];
    lines.extend(warnings.iter().map(|warning| format!("Warning: {warning}")));
    lines.join("\n")
}

/// `settleApproval(db, engine, conversation, proposalCommentId, applied)`: the comment under the
/// card either way; for an approval, the conversation's job and its occurrences, the pushes and
/// the engine told.
fn settle_approval(
    view: &AssistView,
    conversation: &Value,
    message_id: &str,
    applied: &Value,
) -> Outcome<Value> {
    let store = view.store();
    let is_ok = field(applied, "ok") == &Value::Bool(true);
    comments::post_comment(
        store,
        &json!({
            "itemId": field(conversation, "id"),
            "author": { "type": "human" },
            "kind": if is_ok { "approval" } else { "rejection" },
            "parentId": message_id,
            "body": if is_ok {
                approval_note(applied)
            } else {
                format!("Not applied. {}", text(field(applied, "reason")))
            },
        }),
    )?;
    let list =
        |key: &str| -> Vec<Value> { field(applied, key).as_array().cloned().unwrap_or_default() };
    let created = list("created");
    let changed = list("changed");
    if is_ok {
        record_items_from_conversation(store, conversation, &created)?;
        for item in created.iter().chain(&changed) {
            store.push("items:changed", json!({ "itemId": field(item, "id") }));
        }
        view.supervisor().notify_state_change(None);
    }
    let keys = |items: &[Value]| -> Value {
        if is_ok {
            Value::Array(
                items
                    .iter()
                    .map(|item| field(item, "key").clone())
                    .collect(),
            )
        } else {
            json!([])
        }
    };
    Ok(json!({
        "applied": is_ok,
        "problem": if is_ok { Value::Null } else { field(applied, "reason").clone() },
        "createdKeys": keys(&created),
        "changedKeys": keys(&changed),
    }))
}

/// `recordItemsFromConversation(db, conversation, created)` (`jobs/fromDiscussion.ts`): one job
/// per conversation, made on its first approval, and one fired occurrence per item it created.
fn record_items_from_conversation(
    store: &Store,
    conversation: &Value,
    created: &[Value],
) -> Outcome<()> {
    if created.is_empty() {
        return Ok(());
    }
    let now = store.now();
    let name = format!("Conversation {}", text(field(conversation, "key")));
    let job = store.write(|connection| {
        Ok(crate::ported::jobs::conversation_job(
            connection,
            &**store.writer(),
            now,
            field(conversation, "projectId").clone(),
            &name,
            &id_of(conversation),
        ))
    })?;
    let job_id = match job {
        Ok(Some(job_id)) => job_id,
        Ok(None) => return Ok(()),
        Err(error) => return Err(Thrown(error)),
    };
    let at = store.now();
    for item in created {
        let id = store.new_id();
        let item_id = id_of(item);
        store.write(|connection| {
            crate::core::jobs::rows::record_occurrence(
                connection,
                &id,
                &crate::core::jobs::rows::NewOccurrence {
                    job_id: &job_id,
                    due_at: at as f64,
                    status: "fired",
                    fired_at: Some(at as f64),
                    reason: None,
                    item_id: Some(&item_id),
                    offer_comment_id: None,
                },
            )
        })?;
    }
    Ok(())
}

// ── assist:applyChange, scenario:apply ──────────────────────────────

/// `applyAssistModuleChangeCommand`/`applyScenarioChangeCommand`: newest wins, then the save,
/// the note under the card, the module's tests scheduled and the catalogue announced.
async fn apply_change(
    view: &Rc<AssistView>,
    room: Room,
    conversation_id: &str,
    message_id: &str,
) -> Outcome<Value> {
    let store = view.store_rc();
    let conversation = room.conversation_for_write(&store, conversation_id)?;
    let approvable = with_deps(&store, view.supervisor(), |deps| {
        approvable_ids(deps, &conversation, room.kind(), None)
    })?;
    if !approvable.contains(message_id) {
        return Ok(json!({
            "applied": false,
            "problem": "That change has been superseded or already applied. Read the newest one and apply that instead.",
            "conversation": room.view(view, &conversation)?,
        }));
    }
    let applied = with_deps(&store, view.supervisor(), |deps| match room {
        Room::Assist => apply_assist_module_change(deps, &conversation, message_id),
        Room::Scenario => apply_scenario_change(deps, &conversation, message_id),
    })?;
    let is_ok = field(&applied, "ok") == &Value::Bool(true);
    comments::post_comment(
        &store,
        &json!({
            "itemId": field(&conversation, "id"),
            "author": { "type": "human" },
            "kind": if is_ok { "approval" } else { "rejection" },
            "parentId": message_id,
            "body": applied_change_note(&applied),
        }),
    )?;
    if is_ok {
        schedule_module_tests(view, &text(field(field(&applied, "module"), "id"))).await?;
        store.push("config:changed", json!({}));
    }
    view.supervisor().notify_state_change(None);
    Ok(json!({
        "applied": is_ok,
        "problem": if is_ok { Value::Null } else { field(&applied, "reason").clone() },
        "conversation": room.fresh_view(view, &conversation)?,
    }))
}

/// `runner.schedule(moduleId)` on the core's one module test runner (W8 C5's, which `modules:*`
/// use), asked of the core's channels; nothing where no core holds them (a replay, whose runner
/// would have no module host to run on, as the recording's has none).
async fn schedule_module_tests(view: &AssistView, module_id: &str) -> Outcome<()> {
    let Some(core) = view.core() else {
        return Ok(());
    };
    core.call(
        "core.channels.scheduleModuleTests",
        json!({ "moduleId": module_id }),
    )
    .await
    .map(|_| ())
    .map_err(Thrown)
}

// ── assist:proposal ─────────────────────────────────────────────────

/// `readAssistProposal(db, input)`: the card's own message read through the chat's view, and the
/// proposal behind it at full length; `null` for anything that is not a work card in an
/// assistant chat.
fn read_proposal(view: &AssistView, message_id: &str) -> Outcome<Value> {
    let store = view.store();
    let none = || Ok(json!({ "proposal": null }));
    let Some(comment) = comments::get_comment(store, message_id)? else {
        return none();
    };
    let Some(conversation) = item(store, &text(field(&comment, "itemId")))? else {
        return none();
    };
    if field(&conversation, "stepId") != ASSIST_STEP {
        return none();
    }
    let shown = view.assist_view_of(&conversation)?;
    let message = field(&shown, "messages")
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .find(|entry| field(entry, "id") == field(&comment, "id"))
        })
        .cloned();
    let summary = message
        .as_ref()
        .map(|message| field(message, "proposal").clone())
        .unwrap_or(Value::Null);
    let at_length = if field(&comment, "kind") == PROPOSAL_KIND {
        match proposal_of_comment(store, &conversation, message_id, None)? {
            Some(proposal) => Some(describe_proposal(store, &conversation, &proposal)?),
            None => None,
        }
    } else {
        None
    };
    let (Some(message), Some(at_length)) = (message, at_length) else {
        return none();
    };
    if summary.is_null() {
        return none();
    }
    let descriptions = field(&at_length, "descriptions")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let added = field(&at_length, "addedFields")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut next = 0;
    let rows: Vec<Value> = field(&summary, "rows")
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            if field(&row, "kind") != "new" {
                return row;
            }
            let at = next;
            next += 1;
            let mut row = row;
            if let Value::Object(fields) = &mut row {
                fields.insert(
                    "description".into(),
                    descriptions.get(at).cloned().unwrap_or_else(|| json!("")),
                );
                fields.insert(
                    "addedFields".into(),
                    added.get(at).cloned().unwrap_or_else(|| json!([])),
                );
            }
            row
        })
        .collect();
    Ok(json!({
        "proposal": {
            "conversationId": field(&conversation, "id"),
            "canApprove": field(&message, "canApprove"),
            "container": field(&summary, "container"),
            "rows": rows,
            "closed": field(&summary, "closed"),
            "landsOn": field(&at_length, "landsOn"),
        }
    }))
}
