//! The cards for what only a person may do (EO-521, rust/W8.md LD-1): `assist:card` and
//! `assist:applyCard`, answered beside the view they change (`assist_view`), so only where no
//! backend is spawned, as the rest of C8b's presses.
//!
//! - `assist:card` — `readAssistCardCommand`: what a card shows, read now from the database and
//!   the file, never from the agent; an import's needs and a step value's standing asked of the
//!   channels the editor asks.
//! - `assist:applyCard` — `applyAssistCardCommand`: newest wins, the card read again, then done
//!   through the very channel the pipeline editor, the Jobs screen and the Agent tools screen
//!   call (`carryOut*`), and what came of it filed under the card (invariant 8).
//!
//! A card is carried out by calling its channel the way the renderer calls it: the TypeScript's
//! `dispatchIpc`, which in the core is the core's own router with its door ([`CardDoors`],
//! [`RouterDoors`]), so the section lock, the payload's check, the save dialog and the pushes
//! those channels own all come with it. Every channel a card names is the core's where the view
//! is installed; one that is not would be answered by a backend that is not there, and says so.
//! An import card's document is read from the attachment store, the other door.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::assist_view::AssistView;
use super::checks::Checked;
use super::comments::with_deps;
use crate::core::roles::assist_cards::{
    assist_card_of, card_outcome, file_card_outcome, live_step,
};
use crate::core::roles::assist_output::get_pipeline;
use crate::core::roles::cli_tool_cards::{
    cli_tool_card_detail, cli_tools_assign_detail, cli_tools_assign_press, cli_tools_assigned_said,
    is_cli_tool_card,
};
use crate::core::roles::conversation_view::{Kind, approvable_ids};
use crate::core::roles::item_type_cards::{
    is_item_type_card, item_type_card_detail, item_type_update_payload,
};
use crate::core::roles::item_type_commands::get_item_type;
use crate::core::roles::job_cards::{
    created_job_said, filed_item_said, is_job_card, job_card_detail, job_update_payload, kept_job,
    trigger_of_card,
};
use crate::core::roles::prompts::ASSIST_STEP;
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::trials::publish_card::{TrialPublishRead, read_trial_publish};
use crate::ported::{expected, object, ok, refused};
use crate::router::{Answer, Fallback, Request, Router};

/// The presses answered here, where the view is installed.
pub const CHANNELS: [&str; 2] = ["assist:card", "assist:applyCard"];

/// `TRIAL_PUBLISH_CARD_KIND`.
// recorded-literal: the constant TRIAL_PUBLISH_CARD_KIND from @eo/core
const TRIAL_PUBLISH_CARD_KIND: &str = "trialPublish";

/// `PIPELINE_NEEDS_PROJECT` (`ipc/pipelineHome.ts`).
const PIPELINE_NEEDS_PROJECT: &str = crate::ported::pipelines_writes::PIPELINE_NEEDS_PROJECT;

// ── The doors ───────────────────────────────────────────────────────

/// What a card's two channels reach beyond the database (`AssistCardDoors`).
pub trait CardDoors {
    /// `dispatchIpc(channel, payload)`: the channel's `IpcResult` envelope, as a window's call
    /// would be answered.
    fn dispatch(&self, channel: &str, payload: Value) -> LocalFuture<Value>;
    /// `attachmentStorage.read(path)`: the file's bytes, or `None` where it cannot be read.
    fn read_attachment(&self, path: &str) -> LocalFuture<Option<Vec<u8>>>;
}

/// The core's own router, once the host has built it: a card's channel dispatched as a window's
/// call is (`Router::dispatch`, the door's lock first), and the attachment read from disk.
pub struct RouterDoors(pub Arc<crate::core::mcp::Routed>);

/// A channel no Rust handler holds where no backend is spawned: refused in the words the host
/// answers such a call with.
struct NotHeld;

impl Fallback for NotHeld {
    fn forward(&self, request: Request) -> Answer {
        eprintln!(
            "[eo-core] an assistant card dispatched {}, which nothing here answers",
            request.channel
        );
        crate::ported::ready(json!({
            "ok": false,
            "error": { "message": "EO's backend is not running, so this could not be answered." },
        }))
    }
}

impl CardDoors for RouterDoors {
    fn dispatch(&self, channel: &str, payload: Value) -> LocalFuture<Value> {
        match self.0.0.get() {
            Some(router) => dispatch_on(router, channel, payload),
            None => NotHeld.forward(not_held(channel)),
        }
    }

    fn read_attachment(&self, path: &str) -> LocalFuture<Option<Vec<u8>>> {
        Box::pin(std::future::ready(std::fs::read(path).ok()))
    }
}

fn not_held(channel: &str) -> Request {
    Request {
        window: "main".into(),
        channel: channel.to_owned(),
        payload: None,
    }
}

fn dispatch_on(router: &Router, channel: &str, payload: Value) -> Answer {
    router.dispatch(
        Request {
            window: "main".into(),
            channel: channel.to_owned(),
            payload: Some(payload),
        },
        &NotHeld,
    )
}

/// A channel's answer: its data, or the refusal's sentence (`dispatched`).
async fn dispatched(doors: &dyn CardDoors, channel: &str, payload: Value) -> Result<Value, String> {
    let answer = doors.dispatch(channel, payload).await;
    if answer.get("ok") == Some(&Value::Bool(true)) {
        return Ok(answer.get("data").cloned().unwrap_or(Value::Null));
    }
    Err(text(&answer["error"]["message"]))
}

// ── Small readers ───────────────────────────────────────────────────

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn s(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

/// `a ?? b` for a sentence: the string, or the fallback for `null`/absent.
fn or(value: &Value, fallback: &str) -> String {
    match value {
        Value::Null => fallback.to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn truthy(value: &Value) -> bool {
    crate::ported::js::truthy(value)
}

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

// ── Payloads ────────────────────────────────────────────────────────

/// `{ conversationId, messageId, index: int >= 0 = 0 }`, and `assist:applyCard`'s press.
struct Press {
    conversation_id: String,
    message_id: String,
    index: f64,
    choices: Value,
    agents: Value,
    value: Option<String>,
    archive_items: bool,
    unticked: Option<Value>,
}

fn string_of(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.number().int().min(0).default(0)`.
fn index_of(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<f64> {
    match fields.get("index") {
        None => Some(0.0),
        Some(Value::Number(number)) => {
            let index = number.as_f64().unwrap_or(f64::NAN);
            if !index.is_finite() || index.fract() != 0.0 {
                issues.push("Invalid input: expected int, received number".into());
                None
            } else if index < 0.0 {
                issues.push("Too small: expected number to be >=0".into());
                None
            } else {
                Some(index)
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    }
}

/// `z.record(z.string(), <value>)`, each value checked by `check`; `default` where absent.
fn record_of(
    fields: &Map<String, Value>,
    key: &str,
    default: Option<Value>,
    check: impl Fn(&Value) -> Option<String>,
    issues: &mut Vec<String>,
) -> Option<Value> {
    match fields.get(key) {
        None => default.or(Some(Value::Null)),
        Some(Value::Object(entries)) => {
            let before = issues.len();
            for value in entries.values() {
                if let Some(issue) = check(value) {
                    issues.push(issue);
                }
            }
            (issues.len() == before).then(|| Value::Object(entries.clone()))
        }
        other => {
            issues.push(expected("record", other));
            None
        }
    }
}

fn card_payload(payload: Option<&Value>, press: bool) -> Checked<Press> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conversation_id = string_of(fields, "conversationId", &mut issues);
    let message_id = string_of(fields, "messageId", &mut issues);
    let index = index_of(fields, &mut issues);
    let mut choices = Some(json!({}));
    let mut agents = Some(Value::Null);
    let mut value = Some(None);
    let mut archive_items = Some(false);
    let mut unticked = Some(None);
    if press {
        choices = record_of(
            fields,
            "choices",
            Some(json!({})),
            |choice| match choice {
                Value::String(choice) if choice == "reuse" || choice == "import" => None,
                _ => Some("Invalid option: expected one of \"reuse\"|\"import\"".into()),
            },
            &mut issues,
        );
        agents = record_of(
            fields,
            "agents",
            None,
            |agent| (!agent.is_string()).then(|| expected("string", Some(agent))),
            &mut issues,
        );
        value = match fields.get("value") {
            None => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            other => {
                issues.push(expected("string", other));
                None
            }
        };
        archive_items = match fields.get("archiveItems") {
            None => Some(false),
            Some(Value::Bool(flag)) => Some(*flag),
            other => {
                issues.push(expected("boolean", other));
                None
            }
        };
        unticked = match fields.get("unticked") {
            None => Some(None),
            Some(Value::Object(entries)) => {
                let before = issues.len();
                let strings = |value: Option<&Value>, issues: &mut Vec<String>| match value {
                    Some(Value::Array(list)) => {
                        for entry in list {
                            if !entry.is_string() {
                                issues.push(expected("string", Some(entry)));
                            }
                        }
                    }
                    other => issues.push(expected("array", other)),
                };
                strings(entries.get("adds"), &mut issues);
                match entries.get("rows") {
                    Some(Value::Array(rows)) => {
                        for row in rows {
                            match row {
                                Value::Object(row) => {
                                    string_of(row, "agentId", &mut issues);
                                    string_of(row, "cli", &mut issues);
                                }
                                other => issues.push(expected("object", Some(other))),
                            }
                        }
                    }
                    other => issues.push(expected("array", other)),
                }
                (issues.len() == before).then(|| Some(Value::Object(entries.clone())))
            }
            other => {
                issues.push(expected("object", other));
                None
            }
        };
    }
    match (
        conversation_id,
        message_id,
        index,
        choices,
        agents,
        value,
        archive_items,
        unticked,
    ) {
        (
            Some(conversation_id),
            Some(message_id),
            Some(index),
            Some(choices),
            Some(agents),
            Some(value),
            Some(archive_items),
            Some(unticked),
        ) if issues.is_empty() => Ok(Press {
            conversation_id,
            message_id,
            index,
            choices,
            agents,
            value,
            archive_items,
            unticked,
        }),
        _ => Err(issues),
    }
}

// ── The channels ────────────────────────────────────────────────────

/// One of [`CHANNELS`], in the `IpcResult` envelope.
pub fn answer(view: &Rc<AssistView>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
    let channel = channel.to_owned();
    let view = Rc::clone(view);
    let checked = card_payload(payload, channel == "assist:applyCard");
    Box::pin(async move {
        let press = match checked {
            Err(issues) => return refused(&channel, issues),
            Ok(press) => press,
        };
        let Some(doors) = view.card_doors() else {
            return internal_error(
                &channel,
                "the assistant's view was installed with no card doors",
            );
        };
        let answered = match channel.as_str() {
            "assist:card" => read_card(&view, doors.as_ref(), &press).await,
            "assist:applyCard" => apply_card(&view, doors.as_ref(), &press).await,
            other => Err(Thrown(format!("the core's cards do not answer {other}"))),
        };
        match answered {
            Ok(data) => ok(data),
            Err(Thrown(error)) => internal_error(&channel, &error),
        }
    })
}

fn item(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| items::get_item(connection, id))
}

/// `assistConversationForRead`: an assistant chat, live or put away.
fn conversation_for_read(store: &Store, id: &str) -> Outcome<Option<Value>> {
    Ok(item(store, id)?.filter(|conversation| conversation["stepId"] == ASSIST_STEP))
}

/// `assistConversationForWrite`: the live assistant chat, or the throw the panel shows.
fn conversation_for_write(store: &Store, id: &str) -> Outcome<Value> {
    let Some(conversation) = item(store, id)? else {
        return Err(Thrown("That conversation does not exist.".into()));
    };
    if conversation["stepId"] != ASSIST_STEP {
        return Err(Thrown("That is not an assist conversation.".into()));
    }
    if !conversation["archivedAt"].is_null() {
        return Err(Thrown("That conversation is closed.".into()));
    }
    Ok(conversation)
}

/// The card `index` of the comment `message_id` in `conversation`, with the comment.
fn card_in(
    view: &AssistView,
    conversation: &Value,
    message_id: &str,
    index: f64,
) -> Outcome<Option<(Value, Value)>> {
    let Some(comment) = comments::get_comment(view.store(), message_id)? else {
        return Ok(None);
    };
    if comment["itemId"] != conversation["id"] {
        return Ok(None);
    }
    let card = with_deps(view.store(), view.supervisor(), |deps| {
        assist_card_of(deps, conversation, &comment, index, None)
    })?;
    Ok(card.map(|card| (comment, card)))
}

/// The pipeline document an import card names, from this chat's own attachments: `(name, text)`
/// or why it cannot be read.
async fn attached_document(
    view: &AssistView,
    doors: &dyn CardDoors,
    conversation: &Value,
    attachment_id: &str,
) -> Outcome<Result<(String, String), String>> {
    let attachment = view.store().read(|connection| {
        crate::core::repo::attachments::get_attachment(connection, attachment_id)
    })?;
    let Some(attachment) = attachment.filter(|file| file["itemId"] == conversation["id"]) else {
        return Ok(Err(
            "The file this card was about is no longer attached to this chat.".into(),
        ));
    };
    let name = text(&attachment["name"]);
    let Some(bytes) = doors.read_attachment(s(&attachment["path"])).await else {
        return Ok(Err(format!(
            "{name} can no longer be read from this machine."
        )));
    };
    Ok(Ok((name, String::from_utf8_lossy(&bytes).into_owned())))
}

/// `chatPipelineProjectId(db, conversation.projectId)`.
fn chat_project(store: &Store, conversation: &Value) -> Outcome<Value> {
    store.read(|connection| {
        crate::core::repo::projects::chat_pipeline_project_id(
            connection,
            &conversation["projectId"],
        )
    })
}

/// `itemsArchivedWithPipeline(db, pipelineId)`: the typed items on the pipeline's live steps
/// not archived already.
fn items_archived_with_pipeline(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT count(*) FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             WHERE items.archived_at IS NULL AND items.step_id IN \
             (SELECT id FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL)",
            &[bound(pipeline_id)],
        )?
        .map_or(json!(0), |row| js(&row[0])))
    })
}

// ── assist:card ─────────────────────────────────────────────────────

/// `readAssistCardCommand`.
async fn read_card(view: &Rc<AssistView>, doors: &dyn CardDoors, press: &Press) -> Outcome<Value> {
    let nothing = |problem: &str| Ok(json!({ "card": null, "problem": problem }));
    let store = view.store_rc();
    let Some(conversation) = conversation_for_read(&store, &press.conversation_id)? else {
        return nothing("That message is not a card.");
    };
    let Some((comment, card)) = card_in(view, &conversation, &press.message_id, press.index)?
    else {
        return nothing("That message is not a card.");
    };
    let kind = s(&card["kind"]).to_owned();
    let found = |detail: Value| Ok(json!({ "card": detail, "problem": null }));

    if kind == TRIAL_PUBLISH_CARD_KIND {
        let read = with_deps(&store, view.supervisor(), |deps| {
            read_trial_publish(deps, &conversation)
        })?;
        return match read {
            TrialPublishRead::Read { view: shown, .. } => {
                let mut detail = Map::new();
                detail.insert("kind".into(), json!(kind));
                if let Value::Object(fields) = shown {
                    detail.extend(fields);
                }
                found(Value::Object(detail))
            }
            TrialPublishRead::Problem(problem) => nothing(&problem),
        };
    }

    if kind == "pipelineImport" {
        let file = attached_document(view, doors, &conversation, s(&card["attachmentId"])).await?;
        let (name, document) = match file {
            Ok(file) => file,
            Err(reason) => return nothing(&reason),
        };
        let project = chat_project(&store, &conversation)?;
        let checked = dispatched(
            doors,
            "pipelines:importPreflight",
            json!({ "document": document, "into": { "projectId": project } }),
        )
        .await;
        let checked = match checked {
            Ok(checked) => checked,
            Err(reason) => return nothing(&reason),
        };
        if checked["problem"] == PIPELINE_NEEDS_PROJECT {
            return nothing(PIPELINE_NEEDS_PROJECT);
        }
        if checked["preflight"].is_null() {
            return nothing(&format!(
                "{name} is not a pipeline EO can import: {}",
                or(&checked["problem"], "it could not be read.")
            ));
        }
        return found(json!({
            "kind": kind,
            "attachmentName": name,
            "preflight": checked["preflight"],
        }));
    }

    if is_item_type_card(&card) {
        let read = item_type_card_detail(&store, &card)?;
        return detail_or_problem(read);
    }

    if is_job_card(&card) {
        let outcome = with_deps(&store, view.supervisor(), |deps| {
            card_outcome(deps, &conversation, s(&comment["id"]), press.index, None)
        })?;
        let read = job_card_detail(&store, &card, (!outcome.is_null()).then_some(&outcome))?;
        return detail_or_problem(read);
    }

    if kind == "cliToolsAssign" {
        let mut detections = Vec::new();
        for entry in card["add"].as_array().into_iter().flatten() {
            let command = crate::ported::js_trim(s(&entry["command"])).to_owned();
            let detected =
                dispatched(doors, "cliTools:detect", json!({ "command": command })).await;
            detections.push(detected.map_or(Value::Null, |data| data["detection"].clone()));
        }
        return found(cli_tools_assign_detail(&store, &card, &detections)?);
    }
    if is_cli_tool_card(&card) {
        let detection = if kind == "cliToolAdd" {
            let command = crate::ported::js_trim(s(&card["command"])).to_owned();
            dispatched(doors, "cliTools:detect", json!({ "command": command }))
                .await
                .map_or(Value::Null, |data| data["detection"].clone())
        } else {
            Value::Null
        };
        let read = cli_tool_card_detail(&store, &card, &detection)?;
        return detail_or_problem(read);
    }

    if kind == "stepSecret" || kind == "stepVariable" {
        let step_id = s(&card["stepId"]).to_owned();
        let Some((step_name, pipeline)) =
            with_deps(&store, view.supervisor(), |deps| live_step(deps, &step_id))?
        else {
            return nothing("The step this card was about is no longer on its pipeline.");
        };
        let standing = match step_value_held(doors, &card).await {
            Ok(standing) => standing,
            Err(reason) => return nothing(&reason),
        };
        let mut detail = Map::new();
        detail.insert("kind".into(), json!(kind));
        detail.insert("pipelineId".into(), pipeline["id"].clone());
        detail.insert("pipelineName".into(), pipeline["name"].clone());
        detail.insert("stepId".into(), json!(step_id));
        detail.insert("stepName".into(), step_name);
        detail.insert("name".into(), card["name"].clone());
        detail.insert("action".into(), card["action"].clone());
        detail.insert("set".into(), json!(standing.set));
        detail.insert("setAsOther".into(), json!(standing.set_as_other));
        detail.insert(
            "shared".into(),
            standing.shared.map_or(Value::Null, |shared| json!(shared)),
        );
        detail.insert("organisation".into(), json!(standing.organisation));
        return found(Value::Object(detail));
    }

    let Some(pipeline) = get_pipeline(&store, s(&card["pipelineId"]))? else {
        return nothing("The pipeline this card was about no longer exists.");
    };
    let named = |extra: Value| {
        let mut detail = Map::new();
        detail.insert("kind".into(), json!(kind));
        detail.insert("pipelineId".into(), pipeline["id"].clone());
        detail.insert("pipelineName".into(), pipeline["name"].clone());
        if let Value::Object(extra) = extra {
            detail.extend(extra);
        }
        Value::Object(detail)
    };
    let pipeline_id = s(&pipeline["id"]).to_owned();
    match kind.as_str() {
        "pipelineExport" => found(named(json!({}))),
        "pipelineDelete" => {
            let count = items_archived_with_pipeline(&store, &pipeline_id)?;
            found(named(json!({ "itemCount": count })))
        }
        "pipelineDiscardEdits" => {
            let diverged =
                crate::core::channels::pipelines::suggestions::divergence(&store, &pipeline_id)?;
            let version = if diverged["available"].is_null() {
                diverged["basedOn"].clone()
            } else {
                diverged["available"].clone()
            };
            found(named(
                json!({ "line": diverged["line"], "version": version }),
            ))
        }
        "pipelineWebhookUnattended" => {
            let entry = store.read(|connection| {
                crate::ported::pipelines_writes::has_webhook_entry(connection, &pipeline_id)
            })?;
            let managed = crate::core::door::section_lock_for(
                &store,
                "pipelines:setWebhookUnattended",
                Some(&json!({ "pipelineId": pipeline_id })),
            )?;
            found(named(json!({
                "unattended": card["unattended"],
                "current": pipeline["webhookUnattended"],
                "entry": entry,
                "managed": !managed.is_null(),
            })))
        }
        "pipelineKeepMine" => {
            let read = dispatched(
                doors,
                "pipeline:updateConflict",
                json!({ "pipelineId": pipeline_id }),
            )
            .await;
            let held = read.map_or(Value::Null, |data| data["conflict"].clone());
            let held = if held.is_null() {
                Value::Null
            } else {
                json!({
                    "templateTitle": held["templateTitle"],
                    "fromVersion": held["fromVersion"],
                    "toVersion": held["toVersion"],
                })
            };
            found(named(json!({ "held": held })))
        }
        other => Err(Thrown(format!(
            "an assistant card of kind {other} has no reading"
        ))),
    }
}

/// `{ detail }` → `{ card: detail }`; `{ problem }` → `{ card: null, problem }`.
fn detail_or_problem(read: Value) -> Outcome<Value> {
    if let Some(problem) = read.get("problem") {
        return Ok(json!({ "card": null, "problem": problem }));
    }
    Ok(json!({ "card": read["detail"], "problem": null }))
}

/// `StepValueStanding`: where a name stands for one step.
struct Standing {
    set: bool,
    set_as_other: bool,
    shared: Option<&'static str>,
    organisation: bool,
}

/// `stepValueHeld(doors, card)`: through `moduleSecrets:list` and `environmentVariables:list`.
async fn step_value_held(doors: &dyn CardDoors, card: &Value) -> Result<Standing, String> {
    let step_id = s(&card["stepId"]).to_owned();
    let name = s(&card["name"]).to_owned();
    let secrets = dispatched(doors, "moduleSecrets:list", json!({ "stepId": step_id })).await?;
    let variables = dispatched(
        doors,
        "environmentVariables:list",
        json!({ "stepId": step_id }),
    )
    .await?;
    let has = |list: &Value| {
        list.as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry.as_str() == Some(name.as_str()))
    };
    let referenced = |scope: &str| {
        secrets["references"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|reference| reference["scope"] == scope && reference["name"] == name.as_str())
    };
    let secret = (
        has(&secrets["overrides"]) || has(&secrets["stored"]["step"]) || referenced("step"),
        has(&secrets["names"]) || has(&secrets["stored"]["shared"]) || referenced("shared"),
    );
    let named: Vec<&Value> = variables["variables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|variable| variable["name"] == name.as_str())
        .collect();
    let variable = (
        named.iter().any(|entry| entry["scope"] == "step"),
        named.iter().any(|entry| entry["scope"] == "shared"),
    );
    let (mine, other) = if card["kind"] == "stepSecret" {
        (secret, variable)
    } else {
        (variable, secret)
    };
    Ok(Standing {
        set: mine.0,
        set_as_other: other.0,
        shared: if secret.1 {
            Some("secret")
        } else if variable.1 {
            Some("variable")
        } else {
            None
        },
        organisation: has(&secrets["organisation"]),
    })
}

/// `standingSentence(card, standing)`: what a run of the step is given for the name now.
fn standing_sentence(card: &Value, standing: &Standing) -> String {
    let name = s(&card["name"]);
    if standing.organisation {
        return format!(
            "Your organisation sets {name}, so its value is still what a run of this step is given."
        );
    }
    if standing.set || standing.set_as_other {
        return String::new();
    }
    if let Some(shared) = standing.shared {
        let what = if shared == "secret" {
            "secret"
        } else {
            "environment variable"
        };
        return format!("The step now uses the shared {what} {name}.");
    }
    format!("The step now has no value for {name}.")
}

// ── assist:applyCard ────────────────────────────────────────────────

thread_local! {
    /// `pressing`: the cards whose button is being carried out right now, by message and index.
    static PRESSING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// What doing a card came to.
enum Carried {
    /// `{ done, said }`, filed under the card.
    Filed { done: bool, said: String },
    /// `{ retry }`: refused with nothing written, said but not filed.
    Retry(String),
    /// `null`: a save dialog the person closed.
    Nothing,
}

fn filed(done: bool, said: impl Into<String>) -> Carried {
    Carried::Filed {
        done,
        said: said.into(),
    }
}

/// `applyAssistCardCommand`.
async fn apply_card(view: &Rc<AssistView>, doors: &dyn CardDoors, press: &Press) -> Outcome<Value> {
    let store = view.store_rc();
    let conversation = conversation_for_write(&store, &press.conversation_id)?;
    let unchanged = |problem: Option<String>| -> Outcome<Value> {
        Ok(json!({
            "applied": false,
            "problem": problem,
            "said": null,
            "conversation": view.assist_view_of(&conversation)?,
        }))
    };
    // `cardClosed`.
    let outcome = with_deps(&store, view.supervisor(), |deps| {
        card_outcome(deps, &conversation, &press.message_id, press.index, None)
    })?;
    if !outcome.is_null() {
        return unchanged(Some("That card has already been pressed.".into()));
    }
    let approvable = with_deps(&store, view.supervisor(), |deps| {
        approvable_ids(deps, &conversation, Kind::Assist, None)
    })?;
    if !approvable.contains(&press.message_id) {
        return unchanged(Some(
            "That card has been superseded by a newer reply. Read the latest and press that one instead.".into(),
        ));
    }
    let Some((comment, card)) = card_in(view, &conversation, &press.message_id, press.index)?
    else {
        return unchanged(Some("That message is not a card.".into()));
    };
    let kind = s(&card["kind"]).to_owned();
    if kind == TRIAL_PUBLISH_CARD_KIND {
        return unchanged(Some(
            "Publish on this card is its own button, which runs the modules' tests first. Press it there.".into(),
        ));
    }
    if (kind == "stepSecret" || kind == "stepVariable")
        && card["action"] == "set"
        && press.value.as_deref().unwrap_or("").is_empty()
    {
        return unchanged(Some(format!(
            "Type the value for {} on the card first.",
            s(&card["name"])
        )));
    }

    let key = format!(
        "{}#{}",
        press.message_id,
        eo_js::number_to_string(press.index)
    );
    if PRESSING.with(|pressing| !pressing.borrow_mut().insert(key.clone())) {
        return unchanged(Some("That card is already being pressed.".into()));
    }
    let carried = carry_out(view, doors, &conversation, &card, press).await;
    PRESSING.with(|pressing| pressing.borrow_mut().remove(&key));
    let (done, said) = match carried? {
        Carried::Nothing => return unchanged(None),
        Carried::Retry(retry) => return unchanged(Some(retry)),
        Carried::Filed { done, said } => (done, said),
    };

    with_deps(&store, view.supervisor(), |deps| {
        file_card_outcome(
            deps,
            &conversation,
            &comment,
            press.index,
            &json!({ "done": done, "said": said }),
        )
    })?;
    view.supervisor().notify_state_change(None);
    let now = item(&store, s(&conversation["id"]))?;
    Ok(json!({
        "applied": done,
        "problem": if done { Value::Null } else { json!(said) },
        "said": said,
        "conversation": view.assist_view_of(now.as_ref().unwrap_or(&conversation))?,
    }))
}

/// `carryOut`.
async fn carry_out(
    view: &Rc<AssistView>,
    doors: &dyn CardDoors,
    conversation: &Value,
    card: &Value,
    press: &Press,
) -> Outcome<Carried> {
    let store = view.store_rc();
    let kind = s(&card["kind"]);
    if kind == TRIAL_PUBLISH_CARD_KIND {
        return Ok(Carried::Nothing);
    }
    if kind == "stepSecret" || kind == "stepVariable" {
        return carry_out_step_value(view, doors, card, press.value.as_deref()).await;
    }
    if is_item_type_card(card) {
        return carry_out_item_type(&store, doors, card).await;
    }
    if is_job_card(card) {
        return carry_out_job(&store, doors, card, press.archive_items).await;
    }
    if kind == "cliToolsAssign" {
        return carry_out_cli_tools_assign(&store, doors, card, press.unticked.as_ref()).await;
    }
    if is_cli_tool_card(card) {
        return carry_out_cli_tool(&store, doors, card).await;
    }
    if kind == "pipelineImport" {
        let file = attached_document(view, doors, conversation, s(&card["attachmentId"])).await?;
        let (_, document) = match file {
            Ok(file) => file,
            Err(reason) => return Ok(filed(false, format!("Nothing was imported: {reason}"))),
        };
        let project = chat_project(&store, conversation)?;
        let mut payload = Map::new();
        payload.insert("document".into(), json!(document));
        payload.insert("choices".into(), press.choices.clone());
        payload.insert(
            "agents".into(),
            if press.agents.is_null() {
                json!({})
            } else {
                press.agents.clone()
            },
        );
        payload.insert("projectId".into(), Value::Null);
        payload.insert("into".into(), json!({ "projectId": project }));
        let imported = match dispatched(doors, "pipelines:import", Value::Object(payload)).await {
            Ok(imported) => imported,
            Err(reason) => return Ok(filed(false, format!("Nothing was imported: {reason}"))),
        };
        if !truthy(&imported["imported"]) || imported["pipelineId"].is_null() {
            return Ok(filed(
                false,
                format!(
                    "Nothing was imported: {}",
                    or(&imported["problem"], "EO refused it.")
                ),
            ));
        }
        return Ok(filed(true, imported_note(&store, &imported)?));
    }

    let pipeline_id = s(&card["pipelineId"]).to_owned();
    let name = get_pipeline(&store, &pipeline_id)?.map_or_else(
        || "The pipeline".to_owned(),
        |pipeline| text(&pipeline["name"]),
    );
    Ok(match kind {
        "pipelineExport" => {
            let exported = dispatched(
                doors,
                "pipelines:export",
                json!({ "pipelineId": pipeline_id, "destination": "file" }),
            )
            .await;
            match exported {
                Err(reason) => filed(false, format!("Nothing was exported: {reason}")),
                Ok(exported) if truthy(&exported["written"]) && !exported["path"].is_null() => {
                    filed(
                        true,
                        format!("Exported {name} to {}.", text(&exported["path"])),
                    )
                }
                Ok(exported) if !exported["problem"].is_null() => filed(
                    false,
                    format!("Nothing was exported: {}", text(&exported["problem"])),
                ),
                Ok(_) => Carried::Nothing,
            }
        }
        "pipelineDelete" => {
            match dispatched(doors, "pipelines:delete", json!({ "id": pipeline_id })).await {
                Err(reason) => filed(false, format!("{name} was not deleted: {reason}")),
                Ok(deleted) if truthy(&deleted["blockedByActiveRun"]) => filed(
                    false,
                    format!(
                        "{name} was not deleted: a run is working on one of its items. Let it finish, or stop it, and ask again."
                    ),
                ),
                Ok(deleted) if !truthy(&deleted["deleted"]) => {
                    filed(false, format!("{name} was not deleted."))
                }
                Ok(deleted) => {
                    let count = deleted["archivedItemCount"].as_f64().unwrap_or(0.0);
                    let with = if count == 0.0 {
                        String::new()
                    } else {
                        let items = if count == 1.0 {
                            "item".to_owned()
                        } else {
                            format!("{} items", eo_js::number_to_string(count))
                        };
                        let were = if count == 1.0 { "was" } else { "were" };
                        format!(", with the {items} that {were} on it")
                    };
                    filed(true, format!("Deleted {name}. It is in the Archive{with}."))
                }
            }
        }
        "pipelineDiscardEdits" => {
            match dispatched(
                doors,
                "pipelines:discardEdits",
                json!({ "pipelineId": pipeline_id }),
            )
            .await
            {
                Err(reason) => filed(
                    false,
                    format!("Your edits to {name} were not discarded: {reason}"),
                ),
                Ok(discarded) if !truthy(&discarded["discarded"]) => filed(
                    false,
                    format!(
                        "Your edits to {name} were not discarded: {}",
                        or(&discarded["problem"], "EO refused it.")
                    ),
                ),
                Ok(discarded) => {
                    let version = if discarded["version"].is_null() {
                        String::new()
                    } else {
                        format!(" It is back on v{}.", text(&discarded["version"]))
                    };
                    filed(
                        true,
                        format!(
                            "Discarded this machine's edits to {name}.{version} Your organisation's updates apply to it again."
                        ),
                    )
                }
            }
        }
        "pipelineWebhookUnattended" => {
            let unattended = truthy(&card["unattended"]);
            match dispatched(
                doors,
                "pipelines:setWebhookUnattended",
                json!({ "pipelineId": pipeline_id, "unattended": card["unattended"] }),
            )
            .await
            {
                Err(reason) => filed(false, format!("{name} was not changed: {reason}")),
                Ok(changed) if !changed["refused"].is_null() => filed(
                    false,
                    format!("{name} was not changed: {}", text(&changed["refused"])),
                ),
                Ok(_) if unattended => filed(
                    true,
                    format!(
                        "{name} now sends webhook items on without a person reading them first. Publishing reports that as a warning rather than refusing."
                    ),
                ),
                Ok(_) => filed(
                    true,
                    format!(
                        "{name} no longer sends webhook items on unread. Publishing is refused again while a step that sends can be reached before a person approves."
                    ),
                ),
            }
        }
        "pipelineKeepMine" => {
            match dispatched(
                doors,
                "pipeline:keepOwnVersion",
                json!({ "pipelineId": pipeline_id }),
            )
            .await
            {
                Err(reason) => filed(false, format!("{name} was not marked resolved: {reason}")),
                Ok(kept) if !truthy(&kept["kept"]) => filed(
                    false,
                    format!(
                        "{name} was not marked resolved: {}",
                        or(&kept["problem"], "EO refused it.")
                    ),
                ),
                Ok(kept) => filed(
                    true,
                    format!(
                        "Kept {name} as it is and skipped the template update to {}. Nothing in the pipeline changed; the next template version is compared with this one.",
                        or(&kept["toVersion"], "its new version")
                    ),
                ),
            }
        }
        other => {
            return Err(Thrown(format!(
                "an assistant card of kind {other} cannot be pressed"
            )));
        }
    })
}

/// `importedNote(db, imported)`: what an import brought, in the editor's Import's words.
fn imported_note(store: &Store, imported: &Value) -> Outcome<String> {
    let name = if imported["pipelineId"].is_null() {
        None
    } else {
        get_pipeline(store, s(&imported["pipelineId"]))?.map(|pipeline| text(&pipeline["name"]))
    };
    let unapproved: Vec<String> = imported["unapprovedModules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect();
    let them = if unapproved.len() == 1 { "it" } else { "them" };
    let kept = core_schemas_actiondefinition_rs::port::kept_definitions_note(
        imported["keptDefinitions"].clone(),
    )
    .map_err(Thrown)?;
    let sentences = [
        format!("Imported {}.", name.as_deref().unwrap_or("the pipeline")),
        if unapproved.is_empty() {
            String::new()
        } else {
            format!(
                "{} arrived unapproved — read and approve {them} under Settings → Modules before this pipeline will publish. Approving runs a module's tests, and every one has to pass.",
                unapproved.join(", ")
            )
        },
        kept,
    ];
    Ok(sentences
        .into_iter()
        .filter(|sentence| !sentence.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

/// `carryOutStepValue`: a step's own secret or variable set or cleared.
async fn carry_out_step_value(
    view: &Rc<AssistView>,
    doors: &dyn CardDoors,
    card: &Value,
    value: Option<&str>,
) -> Outcome<Carried> {
    let step_id = s(&card["stepId"]).to_owned();
    let name = s(&card["name"]).to_owned();
    let clearing = card["action"] == "clear";
    let store = view.store_rc();
    let Some((step_name, pipeline)) =
        with_deps(&store, view.supervisor(), |deps| live_step(deps, &step_id))?
    else {
        let verb = if clearing { "cleared" } else { "set" };
        return Ok(filed(
            false,
            format!("Nothing was {verb}: that step is no longer on its pipeline."),
        ));
    };
    let secret = card["kind"] == "stepSecret";
    let what = if secret {
        format!("The secret {name}")
    } else {
        format!("The environment variable {name}")
    };
    let place = format!(
        "the {} step of {}",
        text(&step_name),
        text(&pipeline["name"])
    );
    let afterwards = || async {
        match step_value_held(doors, card).await {
            Ok(standing) => standing_sentence(card, &standing),
            Err(_) => String::new(),
        }
    };
    let joined = |parts: [String; 2]| {
        parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };

    if clearing {
        let channel = if secret {
            "moduleSecrets:clear"
        } else {
            "environmentVariables:clear"
        };
        return Ok(
            match dispatched(doors, channel, json!({ "name": name, "stepId": step_id })).await {
                Err(reason) => filed(
                    false,
                    format!("{what} was not cleared on {place}: {reason}"),
                ),
                Ok(cleared) if !truthy(&cleared["cleared"]) => {
                    filed(false, format!("{what} was not cleared on {place}."))
                }
                Ok(_) => filed(
                    true,
                    joined([
                        format!("{what} was cleared on {place}."),
                        afterwards().await,
                    ]),
                ),
            },
        );
    }

    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(Carried::Nothing);
    };
    let channel = if secret {
        "moduleSecrets:set"
    } else {
        "environmentVariables:set"
    };
    Ok(
        match dispatched(
            doors,
            channel,
            json!({ "name": name, "value": value, "stepId": step_id }),
        )
        .await
        {
            Err(reason) => filed(false, format!("{what} was not set on {place}: {reason}")),
            Ok(saved) if !truthy(&saved["saved"]) => filed(
                false,
                format!(
                    "{what} was not set on {place}: {}",
                    or(&saved["problem"], "EO refused it.")
                ),
            ),
            Ok(_) => filed(
                true,
                joined([
                    format!(
                        "{what} was set on {place}. The value is kept on this machine, and it is not shown here."
                    ),
                    afterwards().await,
                ]),
            ),
        },
    )
}

/// `carryOutItemType`: an item type added, changed or removed.
async fn carry_out_item_type(
    store: &Store,
    doors: &dyn CardDoors,
    card: &Value,
) -> Outcome<Carried> {
    if card["kind"] == "itemTypeCreate" {
        let name = crate::ported::js_trim(s(&card["label"])).to_owned();
        let created = dispatched(
            doors,
            "itemTypes:create",
            json!({
                "projectId": card["projectId"],
                "label": card["label"],
                "plural": card["plural"],
                "container": card["container"],
                "fields": card["fields"],
            }),
        )
        .await;
        return Ok(match created {
            Err(reason) => filed(false, format!("“{name}” was not added: {reason}")),
            Ok(created) if created["type"].is_null() => filed(
                false,
                format!(
                    "“{name}” was not added: {}",
                    or(&created["problem"], "EO refused it.")
                ),
            ),
            Ok(created) => {
                let project = store.read(|connection| {
                    Ok(first(
                        connection,
                        "SELECT name FROM projects WHERE projects.id = ?1",
                        &[bound(s(&card["projectId"]))],
                    )?
                    .map(|row| text(&js(&row[0]))))
                })?;
                filed(
                    true,
                    format!(
                        "Added the item type “{}” to {}. Items of it are filed as `{}`.",
                        text(&created["type"]["label"]),
                        project.as_deref().unwrap_or("the project"),
                        text(&created["type"]["slug"])
                    ),
                )
            }
        });
    }

    let Some(existing) = get_item_type(store, s(&card["itemTypeId"]))? else {
        return Ok(filed(
            false,
            "Nothing was changed: that item type is not here any more.",
        ));
    };
    let label = text(&existing["label"]);
    if card["kind"] == "itemTypeDelete" {
        return Ok(
            match dispatched(doors, "itemTypes:delete", json!({ "id": existing["id"] })).await {
                Err(reason) => filed(false, format!("“{label}” was not deleted: {reason}")),
                Ok(deleted) if !truthy(&deleted["deleted"]) => filed(
                    false,
                    format!(
                        "“{label}” was not deleted: {}",
                        or(&deleted["problem"], "EO refused it.")
                    ),
                ),
                Ok(_) => filed(true, format!("Deleted the item type “{label}”.")),
            },
        );
    }
    let payload = item_type_update_payload(&existing, card)?;
    Ok(match dispatched(doors, "itemTypes:update", payload).await {
        Err(reason) => filed(false, format!("“{label}” was not changed: {reason}")),
        Ok(updated) if updated["type"].is_null() => filed(
            false,
            format!(
                "“{label}” was not changed: {}",
                or(&updated["problem"], "EO refused it.")
            ),
        ),
        Ok(updated) => filed(
            true,
            format!(
                "Saved the item type “{}” ({}).",
                text(&updated["type"]["label"]),
                text(&updated["type"]["plural"])
            ),
        ),
    })
}

/// `TEST_EVENT_OUTCOME`: what a test event came to, in the Job page's words.
fn test_event_outcome(outcome: &str) -> &'static str {
    match outcome {
        "created" => "it was accepted and filed an item",
        "deduplicated" => {
            "it was taken for an event the job had already seen, so nothing new was filed"
        }
        "rejected_signature" => "its signature did not match, so it was refused",
        "rejected_replay" => "its timestamp was outside the window, so it was refused",
        "malformed" => "it could not be read as an event",
        "over_cap" => "the job's queue of held events is full, so it was refused",
        "held" => {
            "it is held — the job is at its items-per-hour or cannot file work this minute — and is filed when it can be"
        }
        "refused" => "the pipeline's entry rules refused the item it would have filed",
        _ => "undefined",
    }
}

/// `carryOutJob`: a job made, changed or deleted, or a webhook job's button pressed.
async fn carry_out_job(
    store: &Store,
    doors: &dyn CardDoors,
    card: &Value,
    archive_items: bool,
) -> Outcome<Carried> {
    if card["kind"] == "jobCreate" {
        let name = crate::ported::js_trim(s(&card["name"])).to_owned();
        let mut payload = Map::new();
        payload.insert("projectId".into(), card["projectId"].clone());
        payload.insert("name".into(), card["name"].clone());
        payload.insert("trigger".into(), trigger_of_card(&card["trigger"], None));
        payload.insert("pipelineId".into(), card["pipelineId"].clone());
        payload.insert("template".into(), card["template"].clone());
        payload.insert(
            "budgetPerOccurrenceCents".into(),
            card["budgetPerOccurrenceCents"].clone(),
        );
        payload.insert("maxItemsPerHour".into(), card["maxItemsPerHour"].clone());
        if !card["runsOn"].is_null() {
            payload.insert("runsOn".into(), card["runsOn"].clone());
        }
        payload.insert("workspaceId".into(), card["workspaceId"].clone());
        return Ok(
            match dispatched(doors, "jobs:create", Value::Object(payload)).await {
                Err(reason) => filed(false, format!("“{name}” was not created: {reason}")),
                Ok(created) if created["job"].is_null() => filed(
                    false,
                    format!(
                        "“{name}” was not created: {}",
                        or(&created["problem"], "EO refused it.")
                    ),
                ),
                Ok(created) => filed(
                    true,
                    created_job_said(&created["job"], created.get("notice")),
                ),
            },
        );
    }

    let Some(job) = kept_job(store, s(&card["jobId"]))? else {
        return Ok(filed(
            false,
            "Nothing was done: that job is not on the Jobs list any more.",
        ));
    };
    let job_name = text(&job["name"]);
    let job_id = job["id"].clone();
    Ok(match s(&card["kind"]) {
        "jobUpdate" => {
            let payload = match job_update_payload(&job, card)? {
                Ok(payload) => payload,
                Err(problem) => {
                    return Ok(filed(
                        false,
                        format!("“{job_name}” was not changed: {problem}"),
                    ));
                }
            };
            match dispatched(doors, "jobs:update", payload).await {
                Err(reason) => filed(false, format!("“{job_name}” was not changed: {reason}")),
                Ok(updated) if updated["job"].is_null() => filed(
                    false,
                    format!(
                        "“{job_name}” was not changed: {}",
                        or(&updated["problem"], "EO refused it.")
                    ),
                ),
                Ok(updated) => {
                    let notice = match &updated["notice"] {
                        Value::Null => String::new(),
                        notice => text(notice),
                    };
                    let saved = format!("Saved the job “{}”.", text(&updated["job"]["name"]));
                    filed(
                        true,
                        [saved, notice]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" "),
                    )
                }
            }
        }
        "jobDelete" => {
            match dispatched(
                doors,
                "jobs:delete",
                json!({ "jobId": job_id, "archiveItems": archive_items }),
            )
            .await
            {
                Err(reason) => filed(false, format!("“{job_name}” was not deleted: {reason}")),
                Ok(deleted) if !truthy(&deleted["deleted"]) => {
                    filed(false, format!("“{job_name}” was not deleted."))
                }
                Ok(deleted) => {
                    let count = deleted["archivedItemCount"].as_f64().unwrap_or(0.0);
                    let items = if archive_items {
                        if count == 0.0 {
                            "It had filed no item that was not archived already.".to_owned()
                        } else if count == 1.0 {
                            "The item it filed was archived with it.".to_owned()
                        } else {
                            format!(
                                "The {} items it filed were archived with it.",
                                eo_js::number_to_string(count)
                            )
                        }
                    } else {
                        "The items it filed are left where they are.".to_owned()
                    };
                    filed(true, format!("Deleted the job “{job_name}”. {items}"))
                }
            }
        }
        "jobWebhook" if card["action"] == "regenerateSecret" => {
            match dispatched(doors, "jobs:regenerateSecret", json!({ "jobId": job_id })).await {
                Err(reason) => filed(
                    false,
                    format!("The secret of “{job_name}” was not replaced: {reason}"),
                ),
                Ok(replaced) if replaced["job"].is_null() => filed(
                    false,
                    format!(
                        "The secret of “{job_name}” was not replaced: {}",
                        or(&replaced["problem"], "EO refused it.")
                    ),
                ),
                Ok(_) => filed(
                    true,
                    format!(
                        "Replaced the signing secret of “{job_name}”. The old one stopped working when this was pressed; read the new one on the job's page and give it to every sender."
                    ),
                ),
            }
        }
        "jobWebhook" => match dispatched(doors, "jobs:testEvent", json!({ "jobId": job_id })).await
        {
            Err(reason) => filed(
                false,
                format!("No test event was sent to “{job_name}”: {reason}"),
            ),
            Ok(tested) if tested["outcome"].is_null() => filed(
                false,
                format!(
                    "No test event was sent to “{job_name}”: {}",
                    or(&tested["problem"], "EO refused it.")
                ),
            ),
            Ok(tested) => {
                let filed_item = if tested["itemId"].is_null() || tested["itemKey"].is_null() {
                    String::new()
                } else {
                    filed_item_said(&json!({ "id": tested["itemId"], "key": tested["itemKey"] }))
                };
                let reason = if tested["problem"].is_null() || tested["outcome"] == "created" {
                    String::new()
                } else {
                    text(&tested["problem"])
                };
                let sent = format!(
                    "Sent a test event to “{job_name}”: {}.",
                    test_event_outcome(s(&tested["outcome"]))
                );
                filed(
                    true,
                    [sent, filed_item, reason]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            }
        },
        other => {
            return Err(Thrown(format!(
                "a job card of kind {other} cannot be pressed"
            )));
        }
    })
}

/// `carryOutCliTool`: a command-line tool added, or given to an agent or taken away.
async fn carry_out_cli_tool(
    store: &Store,
    doors: &dyn CardDoors,
    card: &Value,
) -> Outcome<Carried> {
    if card["kind"] == "cliToolAdd" {
        let name = crate::ported::js_trim(s(&card["name"])).to_owned();
        let saved = dispatched(
            doors,
            "cliTools:save",
            json!({ "name": card["name"], "command": card["command"], "description": card["description"] }),
        )
        .await;
        return Ok(match saved {
            Err(reason) => filed(false, format!("“{name}” was not added: {reason}")),
            Ok(saved) if !truthy(&saved["saved"]) || saved["cliTool"].is_null() => filed(
                false,
                format!(
                    "“{name}” was not added: {}",
                    or(&saved["problem"], "EO refused it.")
                ),
            ),
            Ok(saved) => {
                let tool = &saved["cliTool"];
                filed(
                    true,
                    format!(
                        "Added the command-line tool “{}” (`{}`, id: {}) to the catalogue. No agent is told about it until one is given it.",
                        text(&tool["name"]),
                        text(&tool["command"]),
                        text(&tool["id"])
                    ),
                )
            }
        });
    }

    let (agent_name, tool_name) = store.read(|connection| {
        let agent = first(
            connection,
            "SELECT name FROM agents WHERE agents.id = ?1",
            &[bound(s(&card["agentId"]))],
        )?
        .map(|row| text(&js(&row[0])));
        let tool = first(
            connection,
            "SELECT name FROM cli_tools WHERE cli_tools.id = ?1",
            &[bound(s(&card["cliToolId"]))],
        )?
        .map(|row| text(&js(&row[0])));
        Ok((agent, tool))
    })?;
    let agent_name = agent_name.unwrap_or_else(|| "The agent".to_owned());
    let tool_name = tool_name.map_or_else(
        || "the command-line tool".to_owned(),
        |name| format!("“{name}”"),
    );
    let attached = truthy(&card["attached"]);
    let verb = if attached { "given" } else { "taken away" };
    let ticked = dispatched(
        doors,
        "agentCliTools:set",
        json!({ "agentId": card["agentId"], "cliToolId": card["cliToolId"], "attached": card["attached"] }),
    )
    .await;
    Ok(match ticked {
        Err(reason) => filed(false, format!("{tool_name} was not {verb}: {reason}")),
        Ok(ticked) if ticked["attachments"].is_null() => filed(
            false,
            format!(
                "{tool_name} was not {verb}: {}",
                or(&ticked["problem"], "EO refused it.")
            ),
        ),
        Ok(_) if attached => filed(
            true,
            format!(
                "Gave {agent_name} {tool_name}. It is told about it from its next dispatch, when EO finds the program installed on the machine it runs on."
            ),
        ),
        Ok(_) => filed(
            true,
            format!("{agent_name} is no longer told about {tool_name}, from its next dispatch."),
        ),
    })
}

/// `carryOutCliToolsAssign`: the rows left ticked, through `agentCliTools:assign`; a refusal is
/// said on the card, not filed.
async fn carry_out_cli_tools_assign(
    store: &Store,
    doors: &dyn CardDoors,
    card: &Value,
    unticked: Option<&Value>,
) -> Outcome<Carried> {
    let press = cli_tools_assign_press(store, card, unticked)?;
    if truthy(&press["empty"]) {
        return Ok(Carried::Retry(
            "Nothing on the card is ticked that would change anything. Tick a row, or say what should change.".into(),
        ));
    }
    let applied = match dispatched(doors, "agentCliTools:assign", press["request"].clone()).await {
        Ok(applied) => applied,
        Err(reason) => return Ok(Carried::Retry(format!("Nothing was changed: {reason}"))),
    };
    if !truthy(&applied["applied"]) {
        return Ok(Carried::Retry(format!(
            "Nothing was changed. {} Untick that row and press again, or say what should change.",
            or(&applied["problem"], "EO refused it.")
        )));
    }
    Ok(filed(
        true,
        cli_tools_assigned_said(store, &press, &applied)?,
    ))
}
