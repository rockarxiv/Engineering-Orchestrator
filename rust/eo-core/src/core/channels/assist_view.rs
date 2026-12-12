//! The assistant's view (rust/W8.md, C8a): a conversation rendered, numbered and watched where it
//! is written, with the rooms the channels open and the channels that only read or rearrange them.
//!
//! S13b left the view, its numbering (`assistDeltaSeq`) and its watcher (`watchAssistDeltas`) with
//! the backend, asked over `call pack.assist.*` and `call pack.scenario.*`, because a delta is
//! worked out from the view at the moment of the push it follows, and a view is numbered where it
//! is rendered: two processes numbering one chat would each spend numbers the other never sent.
//! So they move together, and only where no backend is spawned (`eo-core-host --no-backend`, the
//! harness's `rust`), as B1's boot and D1's quit did. With a backend nothing here is installed,
//! and every channel and door stays as it was.
//!
//! Installed, [`AssistView`] answers:
//!
//! - the doors S13b's channels ask (`conversations.rs`' `Removal::door`): `assist.view`,
//!   `assist.clearRoom`, `assist.sendPrepare`, `assist.sendPost`, `assist.agentId`,
//!   `assist.shownId`, `assist.freshView`, and `scenario.view`, `scenario.clearRoom`,
//!   `scenario.sendPrepare`, `scenario.sendPost` (`AssistDoors` and `ScenarioDoors`), each as the
//!   TypeScript answers it;
//! - [`CHANNELS`]: `assist:open`, `assist:new`, `assist:resume`, `assist:reorder`,
//!   `assist:settings`, `assist:earlier`, `assist:withdraw`, `assist:fork`, `scenario:open`,
//!   `runs:steps`, `runs:live` and `view:current` ([`super::current_view`]), with their
//!   registrations' pushes;
//! - the watcher: every `items:changed` naming a chat a numbered view has been served for builds
//!   the view `assist:open` would answer with now and sends what differs as `assist:delta`
//!   ([`items_changed`]), called from the host as the push is made, on the actor, so the view is
//!   the one at the moment of the push.
//!
//! The view is `roles::conversation_view`'s; the drafts of a running turn are the installed
//! supervisor's (`liveDrafts`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::checks::Checked;
use super::commands::{active_project_id, field, text};
use super::comments::{Message, deliver_to_live_run, with_deps};
use super::live::LiveSupervisor;
use super::removals::Removal;
use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem, no_such_method};
use crate::core::owns::RustOwns;
use crate::core::roles::architect::architect_agent;
use crate::core::roles::assist::{
    clear_assist_room, fresh_assist_room, list_assist_threads, new_assist_room, open_assist_room,
    record_assist_board, reorder_assist_conversation, resume_assist_room,
    shown_assist_conversation,
};
use crate::core::roles::assist_deltas::AssistDeltas;
use crate::core::roles::conversation_thread::thread_of;
use crate::core::roles::conversation_view::{
    Caches, Drafts, Kind, Page, ViewDeps, answerable_question_ids, approvable_ids,
    conversation_view, run_live_turn, run_steps, settings_for,
};
use crate::core::roles::prompts::{ASSIST_SETTINGS_KEY, ASSIST_STEP, SCENARIO_STEP};
use crate::core::roles::scenario::{
    clear_scenario_room, open_scenario_room, scenario_module, scenario_module_id_of,
};
use crate::core::store::{Outcome, Store, Thrown, comments, items, runs};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::write::Writer;
use crate::ported::{check_void, expected, js_trim, object, ok, refused};
use crate::router::{Answer, Request, Router};

/// The subsystem's name: `core.assistView.*`.
pub const NAME: &str = "assistView";

/// The channels it answers, where it is installed.
pub const CHANNELS: [&str; 12] = [
    "assist:open",
    "assist:new",
    "assist:resume",
    "assist:reorder",
    "assist:settings",
    "assist:earlier",
    "assist:withdraw",
    "assist:fork",
    "scenario:open",
    "runs:steps",
    "runs:live",
    "view:current",
];

thread_local! {
    /// The view this thread's core installed: only on the actor, only with no backend.
    static INSTALLED: RefCell<Option<Rc<AssistView>>> = const { RefCell::new(None) };
}

/// The view installed on this thread, if any.
pub fn installed() -> Option<Rc<AssistView>> {
    INSTALLED.with(|installed| installed.borrow().clone())
}

/// Installs `view` on this thread (or takes it away), as [`install`] does on the actor: for a
/// replay, which answers on its own thread.
pub fn set_installed(view: Option<Rc<AssistView>>) {
    INSTALLED.with(|installed| *installed.borrow_mut() = view);
}

/// The installed supervisor's drafts (`liveDrafts`), none without one.
struct SupervisorDrafts;

impl Drafts for SupervisorDrafts {
    fn snapshot(&self, run_id: &str, stored_through: f64) -> Value {
        match crate::core::supervisor::install::installed() {
            Some(supervisor) => supervisor.live_drafts.snapshot(run_id, stored_through),
            None => json!([]),
        }
    }
    fn last_id(&self, run_id: &str) -> u64 {
        crate::core::supervisor::install::installed()
            .map_or(0, |supervisor| supervisor.live_drafts.last_id(run_id))
    }
}

/// `platform.hasWindow()`, asked of the host's windows from the actor.
pub type HasWindow = Arc<dyn Fn() -> bool + Send + Sync>;

/// What the view needs, and what it keeps between views: the numbers and snapshots of the
/// deltas, and the view's caches.
pub struct AssistView {
    core: Weak<Core>,
    /// `platform.hasWindow()`: whether the main window is open, as the host's windows say.
    has_window: HasWindow,
    store: Rc<Store>,
    supervisor: Rc<dyn LiveSupervisor>,
    drafts: Rc<dyn Drafts>,
    deltas: RefCell<AssistDeltas>,
    caches: Caches,
    /// What the cards' channels dispatch into and read files through (`assist_cards`, LD-1):
    /// the core's own router where the host installs the view; none until set.
    card_doors: RefCell<Option<Rc<dyn super::assist_cards::CardDoors>>>,
}

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

fn thrown(message: &str) -> Thrown {
    Thrown(message.to_owned())
}

fn id_of(value: &Value) -> String {
    text(field(value, "id"))
}

impl AssistView {
    pub fn new(
        core: Weak<Core>,
        has_window: HasWindow,
        store: Rc<Store>,
        supervisor: Rc<dyn LiveSupervisor>,
        drafts: Rc<dyn Drafts>,
    ) -> Self {
        Self {
            core,
            has_window,
            store,
            supervisor,
            drafts,
            deltas: RefCell::new(AssistDeltas::new()),
            caches: Caches::default(),
            card_doors: RefCell::new(None),
        }
    }

    /// The doors `assist:card` and `assist:applyCard` reach through (`AssistCardDoors`).
    pub fn set_card_doors(&self, doors: Rc<dyn super::assist_cards::CardDoors>) {
        *self.card_doors.borrow_mut() = Some(doors);
    }

    /// The cards' doors, once set.
    pub(super) fn card_doors(&self) -> Option<Rc<dyn super::assist_cards::CardDoors>> {
        self.card_doors.borrow().clone()
    }

    /// `conversationView(db, conversation, kind, page?)` over this view's store and caches.
    fn render(&self, conversation: &Value, kind: Kind, page: Option<&Page>) -> Outcome<Value> {
        with_deps(&self.store, self.supervisor.as_ref(), |deps| {
            conversation_view(
                ViewDeps {
                    deps,
                    drafts: self.drafts.as_ref(),
                    caches: &self.caches,
                },
                conversation,
                kind,
                page,
            )
        })
    }

    /// `toView(db, conversation)`: the assistant's chat, numbered with the last `assist:delta` it
    /// already includes, the boundary delta published first where it is newer.
    fn numbered(&self, conversation: &Value) -> Outcome<Value> {
        let mut view = self.render(conversation, Kind::Assist, None)?;
        let (seq, boundary) = self.deltas.borrow_mut().seq_for_view(&view);
        if let Some(boundary) = boundary {
            self.store.push("assist:delta", boundary);
        }
        if let Value::Object(fields) = &mut view {
            fields.insert("deltaSeq".into(), json!(seq));
        }
        Ok(view)
    }

    fn project(&self) -> Outcome<Option<String>> {
        Ok(active_project_id(&self.store)?.as_str().map(str::to_owned))
    }

    fn item(&self, id: &str) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| items::get_item(connection, id))
    }

    /// `assistDeltaView(db, conversationId)`: the view `assist:open` would answer with for a chat
    /// now, unnumbered; `None` for an item that is not an assistant chat, or no longer exists.
    fn delta_view(&self, conversation_id: &str) -> Outcome<Option<Value>> {
        match self.item(conversation_id)? {
            Some(conversation) if field(&conversation, "stepId") == ASSIST_STEP => {
                self.render(&conversation, Kind::Assist, None).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// `watchAssistDeltas`' listener: an `items:changed` naming `item_id`.
    pub fn items_changed(&self, item_id: &str) {
        if !self.deltas.borrow().watches(item_id) {
            return;
        }
        let view = self.delta_view(item_id).map_err(|Thrown(error)| error);
        let delta = self.deltas.borrow_mut().items_changed(item_id, view);
        if let Some(delta) = delta {
            self.store.push("assist:delta", delta);
        }
    }

    /// `openedRoom(db, announce)`: the chat on show, with the list told (`items:changed`) when
    /// opening archived or started one.
    fn opened_room(&self) -> Outcome<Value> {
        let project = self.project()?;
        let room = open_assist_room(&self.store, project.as_deref())?;
        let swept = field(&room, "swept").as_f64().unwrap_or(0.0);
        if field(&room, "resumed") != &Value::Bool(true) || swept > 0.0 {
            self.store.push("items:changed", json!({}));
        }
        Ok(field(&room, "conversation").clone())
    }

    /// `publishedPageNow()`: what the window beside the chat last published, asked of the view
    /// the core holds; null where nothing was, or nothing holds one.
    async fn published_page(&self) -> Value {
        let Some(core) = self.core.upgrade() else {
            return Value::Null;
        };
        match core.call("core.view.published", json!({})).await {
            Ok(published) => field(&published, "page").clone(),
            Err(_) => Value::Null,
        }
    }

    /// `pipelineOnScreen(db, page, beside)`: the board a page descriptor names, or `None`.
    fn pipeline_on_screen(&self, page: &Value, beside: &Value) -> Outcome<Option<String>> {
        let home = is_chat_home(page)?;
        let screen = if home { beside } else { page };
        if screen.is_null() {
            return Ok(None);
        }
        let route = core_schemas_pagedescriptor_rs::port::assist_page_route_of(screen.clone())
            .map_err(Thrown)?;
        let Some(route) = route else {
            return Ok(None);
        };
        let key = field(&route, "key");
        if key != "pipeline" && key != "pipelineChanges" {
            return Ok(None);
        }
        let implied = if field(&route, "implied") == &Value::Bool(true) {
            Some(json!({ "pipelineId": self.project_board_pipeline_id()? }))
        } else {
            None
        };
        let subject =
            core_schemas_pagedescriptor_rs::port::assist_page_subject_of(screen.clone(), implied)
                .map_err(Thrown)?;
        Ok(subject.as_str().map(str::to_owned))
    }

    /// `projectBoardPipelineId(db)`: the active project's first pipeline with a step on the board.
    fn project_board_pipeline_id(&self) -> Outcome<Value> {
        let project = active_project_id(&self.store)?;
        with_deps(&self.store, self.supervisor.as_ref(), |deps| {
            let scope = if project.is_null() {
                eo_js::undefined_value()
            } else {
                project.clone()
            };
            let pipelines = deps.ask("listPipelines", vec![scope])?;
            for pipeline in pipelines.as_array().map_or(&[][..], Vec::as_slice) {
                let steps =
                    deps.ask("listStepsForPipeline", vec![field(pipeline, "id").clone()])?;
                let steps = steps.as_array().map_or(&[][..], Vec::as_slice);
                if steps.is_empty()
                    || steps
                        .iter()
                        .any(|step| field(step, "offBoard") != &Value::Bool(true))
                {
                    return Ok(field(pipeline, "id").clone());
                }
            }
            Ok(Value::Null)
        })
    }

    /// The files of a message staged into place, the comment posted with them, and put back where
    /// the post failed (`attachmentStorage.prepare`, `rollback`, `finish`).
    fn post_with_files(&self, attachment_ids: &[String], comment: Value) -> Outcome<Value> {
        let files = self.supervisor.attachments();
        let prepared = match &files {
            Some(files) => files
                .prepare(self.store.now(), attachment_ids)
                .map_err(Thrown)?,
            None => Vec::new(),
        };
        let mut comment = comment;
        comment["attachmentRecords"] = Value::Array(prepared.clone());
        let posted = match comments::post_comment(&self.store, &comment) {
            Ok(posted) => posted,
            Err(error) => {
                if let Some(files) = &files {
                    files.rollback(&prepared);
                }
                return Err(error);
            }
        };
        if let Some(files) = &files {
            files.finish(&prepared);
        }
        Ok(posted)
    }

    /// The refusals both rooms' sends make after the room's own (`sendPrepare`).
    fn send_refusals(&self, body: &str, attachment_ids: &[String]) -> Outcome<Value> {
        let Some(agent) = architect_agent(&self.store)? else {
            return Err(thrown("There is no enabled system agent to talk to."));
        };
        if js_trim(body).is_empty() && attachment_ids.is_empty() {
            return Err(thrown("A message needs text or an attachment."));
        }
        if !attachment_ids.is_empty() && self.supervisor.attachments().is_none() {
            return Err(thrown("Attachment storage is unavailable."));
        }
        Ok(agent)
    }

    // ── The doors ───────────────────────────────────────────────────

    /// `AssistDoors` and `ScenarioDoors`, answered here.
    pub async fn door(
        self: Rc<Self>,
        removal: &Removal,
        kind: &str,
        method: &str,
        args: Value,
    ) -> Outcome<Value> {
        match (kind, method) {
            ("assist", "view") => {
                let id = text(field(&args, "conversationId"));
                let conversation = self
                    .item(&id)?
                    .ok_or_else(|| Thrown(format!("conversation {id} not found")))?;
                let shown = self.numbered(&conversation)?;
                if let Some(announce) = args.get("announce") {
                    let payload = match announce.get("itemId") {
                        Some(item) if !item.is_null() => json!({ "itemId": item }),
                        _ => json!({}),
                    };
                    self.store.push("items:changed", payload);
                }
                Ok(shown)
            }
            ("assist", "clearRoom") => {
                let project = self.project()?;
                let cleared = clear_assist_room(&self.store, project.as_deref())?;
                let expired = match field(&cleared, "expired") {
                    Value::Null => Value::Null,
                    expired => field(expired, "id").clone(),
                };
                Ok(json!({
                    "conversationId": field(field(&cleared, "conversation"), "id"),
                    "expiredId": expired,
                }))
            }
            ("assist", "sendPrepare") => self.assist_send_prepare(&args).await,
            ("assist", "sendPost") => {
                let conversation_id = text(field(&args, "conversationId"));
                let comment_id = text(field(&args, "commentId"));
                let body = js_trim(&text(field(&args, "body"))).to_owned();
                self.post_with_files(
                    &strings(field(&args, "attachmentIds")),
                    json!({
                        "id": comment_id,
                        "itemId": conversation_id,
                        "author": { "type": "human" },
                        "body": body,
                        "mentions": [{ "type": "agent", "agentId": field(&args, "agentId") }],
                    }),
                )?;
                // Into the turn that is running, when there is one (EO-395).
                let delivery = if field(&args, "deliver") == &Value::Bool(true) {
                    deliver_to_live_run(
                        removal,
                        Message {
                            item_id: conversation_id,
                            comment_id,
                            body,
                            requested: "now".into(),
                        },
                        "conversation",
                    )
                    .await?
                } else {
                    Value::Null
                };
                Ok(json!({ "delivery": delivery }))
            }
            ("assist", "agentId") => Ok(architect_agent(&self.store)?
                .map_or(Value::Null, |agent| field(&agent, "id").clone())),
            ("assist", "shownId") => {
                let project = self.project()?;
                Ok(shown_assist_conversation(&self.store, project.as_deref())?
                    .map_or(Value::Null, |shown| field(&shown, "id").clone()))
            }
            ("assist", "freshView") => {
                let project = self.project()?;
                let fresh = fresh_assist_room(&self.store, project.as_deref())?;
                self.numbered(&fresh)
            }
            ("scenario", "view") => {
                let id = text(field(&args, "conversationId"));
                let conversation = self
                    .item(&id)?
                    .ok_or_else(|| Thrown(format!("conversation {id} not found")))?;
                self.render(&conversation, Kind::Scenario, None)
            }
            ("scenario", "clearRoom") => {
                let module = self.module_for(&text(field(&args, "moduleId")))?;
                let project = active_project_id(&self.store)?;
                let cleared = clear_scenario_room(&self.store, &module, Some(&project))?;
                let archived = match field(&cleared, "cleared") {
                    Value::Null => Value::Null,
                    cleared => field(cleared, "id").clone(),
                };
                Ok(json!({
                    "conversationId": field(field(&cleared, "conversation"), "id"),
                    "archivedId": archived,
                }))
            }
            ("scenario", "sendPrepare") => self.scenario_send_prepare(&args),
            ("scenario", "sendPost") => {
                self.post_with_files(
                    &strings(field(&args, "attachmentIds")),
                    json!({
                        "id": self.store.new_id(),
                        "itemId": field(&args, "conversationId"),
                        "author": { "type": "human" },
                        "body": js_trim(&text(field(&args, "body"))),
                        "mentions": [{ "type": "agent", "agentId": field(&args, "agentId") }],
                    }),
                )?;
                Ok(Value::Null)
            }
            _ => Err(Thrown(format!(
                "the core's assistant view has no door {kind}.{method}"
            ))),
        }
    }

    /// `sendPrepare` (`sendToAssist` up to the message): every refusal, the chat opened (or
    /// started), and the board the message is asked from pinned to the id it will have.
    async fn assist_send_prepare(&self, args: &Value) -> Outcome<Value> {
        let existing = match field(args, "conversationId") {
            Value::String(id) => Some(
                self.item(id)?
                    .ok_or_else(|| thrown("That conversation does not exist."))?,
            ),
            _ => None,
        };
        if let Some(existing) = &existing {
            if field(existing, "stepId") != ASSIST_STEP {
                return Err(thrown("That is not an assist conversation."));
            }
            if !field(existing, "archivedAt").is_null() {
                return Err(thrown("That conversation is closed."));
            }
        }
        let attachment_ids = strings(field(args, "attachmentIds"));
        let agent = self.send_refusals(&text(field(args, "body")), &attachment_ids)?;
        let page = field(args, "page");
        let beside = if is_chat_home(page)? {
            self.published_page().await
        } else {
            Value::Null
        };
        let conversation = match existing {
            Some(existing) => existing,
            None => self.opened_room()?,
        };
        let comment_id = self.store.new_id();
        let board = self.pipeline_on_screen(page, &beside)?;
        let updated =
            record_assist_board(&self.store, &conversation, &comment_id, board.as_deref())?;
        Ok(json!({
            "conversationId": field(&updated, "id"),
            "commentId": comment_id,
            "agentId": field(&agent, "id"),
        }))
    }

    /// `moduleFor(db, moduleId)`: the module a call names, or its refusal thrown.
    fn module_for(&self, module_id: &str) -> Outcome<Value> {
        let found = scenario_module(&self.store, module_id)?;
        if field(&found, "ok") != &Value::Bool(true) {
            return Err(Thrown(text(field(&found, "reason"))));
        }
        Ok(field(&found, "module").clone())
    }

    /// `ScenarioDoors.sendPrepare`.
    fn scenario_send_prepare(&self, args: &Value) -> Outcome<Value> {
        let module_id = text(field(args, "moduleId"));
        let existing = match field(args, "conversationId") {
            Value::String(id) => Some(
                self.item(id)?
                    .ok_or_else(|| thrown("That conversation does not exist."))?,
            ),
            _ => None,
        };
        if let Some(existing) = &existing {
            if field(existing, "stepId") != SCENARIO_STEP {
                return Err(thrown("That is not a scenario conversation."));
            }
            if !field(existing, "archivedAt").is_null() {
                return Err(thrown("That conversation is closed."));
            }
            if scenario_module_id_of(existing).as_deref() != Some(module_id.as_str()) {
                return Err(thrown("That conversation is about another module."));
            }
        }
        let module = self.module_for(&module_id)?;
        let attachment_ids = strings(field(args, "attachmentIds"));
        let agent = self.send_refusals(&text(field(args, "body")), &attachment_ids)?;
        let conversation = match existing {
            Some(existing) => existing,
            None => {
                let project = active_project_id(&self.store)?;
                let room = open_scenario_room(&self.store, &module, Some(&project))?;
                field(&room, "conversation").clone()
            }
        };
        Ok(json!({ "conversationId": field(&conversation, "id"), "agentId": field(&agent, "id") }))
    }

    // ── The channels ────────────────────────────────────────────────

    /// One of [`CHANNELS`], in the `IpcResult` envelope.
    pub fn answer(self: &Rc<Self>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
        // C8b's presses, answered beside the view they change.
        if super::assist_answers::CHANNELS.contains(&channel) {
            return super::assist_answers::answer(self, channel, payload);
        }
        if super::assist_presses::CHANNELS.contains(&channel) {
            return super::assist_presses::answer(self, channel, payload);
        }
        if super::assist_publish::CHANNELS.contains(&channel) {
            return super::assist_publish::answer(self, channel, payload);
        }
        if super::assist_approve::CHANNELS.contains(&channel) {
            return super::assist_approve::answer(self, channel, payload);
        }
        if super::assist_cards::CHANNELS.contains(&channel) {
            return super::assist_cards::answer(self, channel, payload);
        }
        let channel = channel.to_owned();
        if channel == "view:current" {
            let checked = check_void(payload);
            let me = Rc::clone(self);
            return Box::pin(async move {
                match checked {
                    Err(issues) => refused(&channel, issues),
                    Ok(()) => match super::current_view::read(&me).await {
                        Ok(data) => ok(data),
                        Err(Thrown(error)) => internal_error(&channel, &error),
                    },
                }
            });
        }
        let answered = match self.answer_now(&channel, payload) {
            Err(issues) => refused(&channel, issues),
            Ok(Ok(data)) => ok(data),
            Ok(Err(Thrown(error))) => internal_error(&channel, &error),
        };
        Box::pin(std::future::ready(answered))
    }

    fn answer_now(&self, channel: &str, payload: Option<&Value>) -> Checked<Outcome<Value>> {
        Ok(match channel {
            "assist:open" => {
                check_void(payload)?;
                self.opened_room()
                    .and_then(|conversation| self.numbered(&conversation))
                    .map(|view| json!({ "conversation": view }))
            }
            "assist:new" => {
                check_void(payload)?;
                let answered = self.new_chat();
                if answered.is_ok() {
                    self.store.push("items:changed", json!({}));
                }
                answered
            }
            "assist:resume" => {
                let id = one_string(payload, "conversationId")?;
                let answered = self.resume(&id);
                if answered.is_ok() {
                    self.store.push("items:changed", json!({}));
                }
                answered
            }
            "assist:reorder" => {
                let (id, index) = reorder_payload(payload)?;
                let answered = self.reorder(&id, index);
                if answered.is_ok() {
                    self.store.push("assist:changed", json!({}));
                }
                answered
            }
            "assist:settings" => {
                let input = settings_payload(payload)?;
                let id = text(field(&input, "conversationId"));
                let answered = self.update_settings(&input);
                if answered.is_ok() {
                    self.store.push("items:changed", json!({ "itemId": id }));
                }
                answered
            }
            "assist:earlier" => {
                let (id, before, limit) = earlier_payload(payload)?;
                self.read_earlier(&id, before, limit)
            }
            "assist:withdraw" => {
                let fields = object(payload)?;
                let mut issues = Vec::new();
                let id = string_of(fields, "conversationId", &mut issues);
                let message = string_of(fields, "messageId", &mut issues);
                if !issues.is_empty() {
                    return Err(issues);
                }
                let (id, message) = (id.unwrap_or_default(), message.unwrap_or_default());
                let answered = self.withdraw(&id, &message);
                if answered.is_ok() {
                    self.store.push("items:changed", json!({ "itemId": id }));
                }
                answered
            }
            "assist:fork" => {
                let fields = object(payload)?;
                let mut issues = Vec::new();
                let id = string_of(fields, "conversationId", &mut issues);
                let message = string_of(fields, "messageId", &mut issues);
                if !issues.is_empty() {
                    return Err(issues);
                }
                let answered = self.fork(&id.unwrap_or_default(), &message.unwrap_or_default());
                if answered.is_ok() {
                    self.store.push("items:changed", json!({}));
                }
                answered
            }
            "scenario:open" => {
                let module_id = one_string(payload, "moduleId")?;
                self.open_scenario(&module_id)
            }
            "runs:steps" => {
                let run_id = one_string(payload, "runId")?;
                run_steps(&self.store, &run_id).map(|steps| json!({ "steps": steps }))
            }
            "runs:live" => {
                let run_id = one_string(payload, "runId")?;
                run_live_turn(&self.store, self.drafts.as_ref(), &run_id)
                    .map(|turn| json!({ "turn": turn }))
            }
            other => Err(Thrown(format!(
                "the core's assistant view does not answer {other}"
            ))),
        })
    }

    /// `newAssist`: an empty chat on show, with nothing put away (EO-391).
    fn new_chat(&self) -> Outcome<Value> {
        let project = self.project()?;
        let room = new_assist_room(&self.store, project.as_deref())?;
        Ok(json!({ "conversation": self.numbered(field(&room, "conversation"))? }))
    }

    /// `resumeAssist`: another chat shown, or the one on show with the reason it was not.
    fn resume(&self, conversation_id: &str) -> Outcome<Value> {
        let resumed = resume_assist_room(&self.store, conversation_id)?;
        if let Some(problem) = resumed.get("problem") {
            let project = self.project()?;
            let room = open_assist_room(&self.store, project.as_deref())?;
            return Ok(json!({
                "conversation": self.numbered(field(&room, "conversation"))?,
                "problem": problem,
            }));
        }
        Ok(json!({
            "conversation": self.numbered(field(&resumed, "conversation"))?,
            "problem": null,
        }))
    }

    /// `reorderAssist`: an open chat moved, and the list as it now stands.
    fn reorder(&self, conversation_id: &str, index: f64) -> Outcome<Value> {
        let moved = reorder_assist_conversation(&self.store, conversation_id, index)?;
        let mut listed = self.list_assist()?;
        listed["problem"] = field(&moved, "problem").clone();
        Ok(listed)
    }

    /// `listAssist`: the chats a person has, each with what it is doing.
    fn list_assist(&self) -> Outcome<Value> {
        let working: Vec<String> = runs::list_active_runs(&self.store)?
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|run| text(field(run, "itemId")))
            .collect();
        let project = self.project()?;
        let mut conversations = Vec::new();
        for thread in list_assist_threads(&self.store, project.as_deref())? {
            let conversation = field(&thread, "conversation");
            conversations.push(json!({
                "id": field(conversation, "id"),
                "key": field(conversation, "key"),
                "title": field(&thread, "title"),
                "startedAt": field(conversation, "createdAt"),
                "lastActivityAt": field(&thread, "lastActivityAt"),
                "live": field(conversation, "archivedAt").is_null(),
                "shown": field(&thread, "shown"),
                "state": self.chat_state(conversation, &working)?,
            }));
        }
        Ok(json!({ "conversations": conversations }))
    }

    /// `chatState(db, conversation, working)`: the rail's mark.
    fn chat_state(&self, conversation: &Value, working: &[String]) -> Outcome<&'static str> {
        if !field(conversation, "archivedAt").is_null() {
            return Ok("idle");
        }
        let id = id_of(conversation);
        if working.contains(&id) {
            return Ok("working");
        }
        let thread = thread_of(&self.store, &id, None)?;
        let waiting = with_deps(&self.store, self.supervisor.as_ref(), |deps| {
            Ok::<bool, Thrown>(
                !answerable_question_ids(deps, conversation, Some(&thread))?.is_empty()
                    || !approvable_ids(deps, conversation, Kind::Assist, Some(&thread))?.is_empty(),
            )
        })?;
        Ok(if waiting { "waiting" } else { "idle" })
    }

    /// `assistConversationForWrite(db, conversationId)`.
    fn for_write(&self, conversation_id: &str) -> Outcome<Value> {
        let conversation = self
            .item(conversation_id)?
            .ok_or_else(|| thrown("That conversation does not exist."))?;
        if field(&conversation, "stepId") != ASSIST_STEP {
            return Err(thrown("That is not an assist conversation."));
        }
        if !field(&conversation, "archivedAt").is_null() {
            return Err(thrown("That conversation is closed."));
        }
        Ok(conversation)
    }

    /// `updateAssistSettings`: the chat's own model, effort, reasoning and suggested replies.
    fn update_settings(&self, input: &Value) -> Outcome<Value> {
        let conversation = self.for_write(&text(field(input, "conversationId")))?;
        let Some(agent) = architect_agent(&self.store)? else {
            return Err(thrown("There is no enabled system agent to configure."));
        };
        let provider = text(field(&agent, "provider"));
        if let Value::String(effort) = field(input, "reasoningEffort")
            && !effort.is_empty()
        {
            let capabilities = super::backends::capabilities_for(&provider);
            let offered = field(&capabilities, "reasoningEfforts")
                .as_array()
                .is_some_and(|efforts| efforts.iter().any(|offered| offered == effort));
            if !offered {
                return Err(Thrown(format!(
                    "The {provider} backend does not offer reasoning effort \"{effort}\"."
                )));
            }
        }
        let spec = match field(&conversation, "spec") {
            Value::Object(spec) => spec.clone(),
            _ => Map::new(),
        };
        let mut next = match spec.get(ASSIST_SETTINGS_KEY) {
            Some(Value::Object(settings)) => settings.clone(),
            _ => Map::new(),
        };
        if let Some(model) = input.get("model") {
            let trimmed = match model {
                Value::String(model) => js_trim(model).to_owned(),
                _ => String::new(),
            };
            next.insert(
                "model".into(),
                if trimmed.is_empty() {
                    Value::Null
                } else {
                    json!(trimmed)
                },
            );
        }
        for key in ["reasoningEffort", "showReasoning", "suggestReplies"] {
            if let Some(value) = input.get(key) {
                next.insert(key.into(), value.clone());
            }
        }
        let mut spec = spec;
        spec.insert(ASSIST_SETTINGS_KEY.into(), Value::Object(next));
        let id = id_of(&conversation);
        let updated =
            crate::core::roles::assist::update_item_spec(&self.store, &id, &Value::Object(spec))?;
        let settings = with_deps(&self.store, self.supervisor.as_ref(), |deps| {
            settings_for(deps, &updated, Kind::Assist)
        })?;
        Ok(json!({ "settings": settings, "conversation": self.numbered(&updated)? }))
    }

    /// `readEarlierAssist`: a page of an assistant chat's older messages.
    fn read_earlier(&self, conversation_id: &str, before: String, limit: f64) -> Outcome<Value> {
        let conversation = self
            .item(conversation_id)?
            .filter(|conversation| field(conversation, "stepId") == ASSIST_STEP)
            .ok_or_else(|| thrown("That is not an assist conversation."))?;
        let view = self.render(
            &conversation,
            Kind::Assist,
            Some(&Page {
                before: Some(before),
                limit: Some(limit),
            }),
        )?;
        let earlier = match field(&view, "earlier") {
            Value::Null => json!(0),
            earlier => earlier.clone(),
        };
        Ok(json!({ "messages": field(&view, "messages"), "earlier": earlier }))
    }

    /// `withdrawAssistMessage`: a queued message taken back before its turn starts.
    fn withdraw(&self, conversation_id: &str, message_id: &str) -> Outcome<Value> {
        let conversation = self.for_write(conversation_id)?;
        let id = id_of(&conversation);
        let comment = comments::get_comment(&self.store, message_id)?;
        let assistant = architect_agent(&self.store)?;
        let running = runs::list_active_runs(&self.store)?
            .as_array()
            .and_then(|runs| runs.iter().find(|run| field(run, "itemId") == id.as_str()))
            .cloned();
        let waiting = match &comment {
            Some(comment)
                if field(comment, "itemId") == id.as_str()
                    && field(comment, "authorType") == "human"
                    && running
                        .as_ref()
                        .is_none_or(|run| field(run, "initiationId") != field(comment, "id")) =>
            {
                let mentions = comments::list_mentions_for_comment(&self.store, &id_of(comment))?;
                let assistant_id = assistant.as_ref().map(|agent| field(agent, "id"));
                mentions.as_array().is_some_and(|mentions| {
                    mentions.iter().any(|mention| {
                        field(mention, "status") == "open"
                            && field(mention, "targetType") == "agent"
                            && assistant_id.is_some_and(|agent| field(mention, "targetId") == agent)
                    })
                })
            }
            _ => false,
        };
        let Some(comment) = comment.filter(|_| waiting) else {
            return Ok(
                json!({ "withdrawn": false, "conversation": self.numbered(&conversation)? }),
            );
        };
        let comment_id = id_of(&comment);
        comments::dismiss_open_mentions_for_comment(&self.store, &comment_id)?;
        comments::post_comment(
            &self.store,
            &json!({
                "itemId": id,
                "author": { "type": "engine" },
                "kind": "note",
                "parentId": comment_id,
                "body": "Taken back before the assistant read it.",
                "parseBodyMentions": false,
            }),
        )?;
        Ok(json!({ "withdrawn": true, "conversation": self.numbered(&conversation)? }))
    }

    /// `forkAssistConversation`: a new chat holding this one's conversation up to a message.
    fn fork(&self, conversation_id: &str, message_id: &str) -> Outcome<Value> {
        let source = self
            .item(conversation_id)?
            .filter(|source| field(source, "stepId") == ASSIST_STEP)
            .ok_or_else(|| thrown("That is not an assist conversation."))?;
        let source_id = id_of(&source);
        let source_key = text(field(&source, "key"));
        let mut in_order = comments::list_comments_for_item(&self.store, &source_id)?;
        in_order.sort_by(|a, b| {
            let difference = field(a, "createdAt").as_f64().unwrap_or(f64::NAN)
                - field(b, "createdAt").as_f64().unwrap_or(f64::NAN);
            if difference != 0.0 && !difference.is_nan() {
                return difference.total_cmp(&0.0);
            }
            if crate::ported::js::utf16_cmp(&id_of(a), &id_of(b)) == std::cmp::Ordering::Less {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        });
        let Some(cut) = in_order
            .iter()
            .position(|comment| field(comment, "id") == message_id)
        else {
            return Ok(json!({
                "conversation": self.numbered(&source)?,
                "problem": "That message is not in this conversation any more.",
            }));
        };
        // One write: a fork that failed half way would be a chat with half a conversation in it.
        self.store.begin()?;
        let forked = (|| -> Outcome<Value> {
            let project = match field(&source, "projectId") {
                Value::String(project) => Some(project.clone()),
                _ => None,
            };
            let opened = field(
                &new_assist_room(&self.store, project.as_deref())?,
                "conversation",
            )
            .clone();
            let opened_id = id_of(&opened);
            let note = |author: Value, body: String| {
                comments::post_comment(
                    &self.store,
                    &json!({
                        "itemId": opened_id,
                        "author": author,
                        "kind": "note",
                        "body": body,
                        "parseBodyMentions": false,
                    }),
                )
            };
            note(
                json!({ "type": "engine" }),
                format!("Forked from {source_key}."),
            )?;
            for comment in &in_order[..=cut] {
                let files: Vec<String> = field(comment, "attachments")
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|attachment| text(field(attachment, "name")))
                    .filter(|name| !name.is_empty())
                    .collect();
                let said = text(field(comment, "body"));
                let body = if files.is_empty() {
                    said
                } else {
                    format!(
                        "{said}{}Attached in {source_key}: {}",
                        if said.is_empty() { "" } else { "\n\n" },
                        files.join(", ")
                    )
                };
                if js_trim(&body).is_empty() {
                    continue;
                }
                let author = match (field(comment, "authorType"), field(comment, "authorId")) {
                    (Value::String(kind), Value::String(agent))
                        if kind == "agent" && !agent.is_empty() =>
                    {
                        json!({ "type": "agent", "agentId": agent })
                    }
                    (Value::String(kind), _) if kind == "human" => json!({ "type": "human" }),
                    _ => json!({ "type": "engine" }),
                };
                note(author, body)?;
            }
            Ok(opened)
        })();
        self.store.end(forked.is_ok())?;
        let forked = forked?;
        let now = self.item(&id_of(&forked))?.unwrap_or(forked);
        Ok(json!({ "conversation": self.numbered(&now)?, "problem": null }))
    }

    /// `openScenario`: the module's thread, resumed if it has one and started if it has not.
    fn open_scenario(&self, module_id: &str) -> Outcome<Value> {
        let module = self.module_for(module_id)?;
        let project = active_project_id(&self.store)?;
        let room = open_scenario_room(&self.store, &module, Some(&project))?;
        let view = self.render(field(&room, "conversation"), Kind::Scenario, None)?;
        Ok(json!({ "conversation": view }))
    }

    /// The store, for `view:current`.
    pub(super) fn store(&self) -> &Store {
        &self.store
    }

    /// `platform.hasWindow()`, for `view:current`.
    pub(super) fn has_window(&self) -> bool {
        (self.has_window)()
    }

    /// The core, for `view:current`'s asks of the view it holds.
    pub(super) fn core(&self) -> Option<Rc<Core>> {
        self.core.upgrade()
    }

    /// The supervisor, for `view:current`'s repository reads.
    pub(super) fn supervisor(&self) -> &dyn LiveSupervisor {
        self.supervisor.as_ref()
    }

    /// `toView(db, conversation)` of `assistCommands.ts`, numbered, for the presses answered
    /// beside the view (`assist_answers`).
    pub(super) fn assist_view_of(&self, conversation: &Value) -> Outcome<Value> {
        self.numbered(conversation)
    }

    /// `toView(db, conversation)` of `scenarioCommands.ts`, for the scenario chat's presses.
    pub(super) fn scenario_view_of(&self, conversation: &Value) -> Outcome<Value> {
        self.render(conversation, Kind::Scenario, None)
    }

    /// The store, shared, for C8b's presses that answer later.
    pub(super) fn store_rc(&self) -> Rc<Store> {
        Rc::clone(&self.store)
    }

    /// The supervisor, shared, for C8b's presses that answer later.
    pub(super) fn supervisor_rc(&self) -> Rc<dyn LiveSupervisor> {
        Rc::clone(&self.supervisor)
    }
}

/// `isChatHomeRoute(page.route)`.
fn is_chat_home(page: &Value) -> Outcome<bool> {
    core_schemas_pagedescriptor_rs::port::is_chat_home_route(text(field(page, "route")))
        .map_err(Thrown)
}

/// The strings of an array argument, none for anything else.
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

// ── The payloads, as the contract parses them ───────────────────────

fn string_of(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let found = string_of(fields, key, &mut issues);
    found.filter(|_| issues.is_empty()).ok_or(issues)
}

/// `assist:reorder`: `{ conversationId: string, index: int >= 0 }`.
fn reorder_payload(payload: Option<&Value>) -> Checked<(String, f64)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string_of(fields, "conversationId", &mut issues);
    let index = match fields.get("index") {
        Some(Value::Number(number)) => {
            let index = number.as_f64().unwrap_or(f64::NAN);
            if index.fract() != 0.0 || !index.is_finite() {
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
    };
    match (id, index) {
        (Some(id), Some(index)) if issues.is_empty() => Ok((id, index)),
        _ => Err(issues),
    }
}

/// `assist:settings`: the conversation, and only the keys given.
fn settings_payload(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string_of(fields, "conversationId", &mut issues);
    let mut input = Map::new();
    input.insert("conversationId".into(), json!(id));
    for (key, kind) in [
        ("model", "string"),
        ("reasoningEffort", "string"),
        ("showReasoning", "boolean"),
        ("suggestReplies", "boolean"),
    ] {
        match fields.get(key) {
            None => {}
            Some(Value::Null) if kind == "string" => {
                input.insert(key.into(), Value::Null);
            }
            Some(value @ Value::String(_)) if kind == "string" => {
                input.insert(key.into(), value.clone());
            }
            Some(value @ Value::Bool(_)) if kind == "boolean" => {
                input.insert(key.into(), value.clone());
            }
            other => issues.push(expected(kind, other)),
        }
    }
    if issues.is_empty() {
        Ok(Value::Object(input))
    } else {
        Err(issues)
    }
}

/// `assist:earlier`: `{ conversationId, before, limit: int 1..=500 = 50 }`.
fn earlier_payload(payload: Option<&Value>) -> Checked<(String, String, f64)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string_of(fields, "conversationId", &mut issues);
    let before = string_of(fields, "before", &mut issues);
    let limit = match fields.get("limit") {
        None => Some(50.0),
        Some(Value::Number(number)) => {
            let limit = number.as_f64().unwrap_or(f64::NAN);
            if limit.fract() != 0.0 || !limit.is_finite() {
                issues.push("Invalid input: expected int, received number".into());
                None
            } else if limit <= 0.0 {
                issues.push("Too small: expected number to be >0".into());
                None
            } else if limit > 500.0 {
                issues.push("Too big: expected number to be <=500".into());
                None
            } else {
                Some(limit)
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    };
    match (id, before, limit) {
        (Some(id), Some(before), Some(limit)) if issues.is_empty() => Ok((id, before, limit)),
        _ => Err(issues),
    }
}

// ── On the actor ────────────────────────────────────────────────────

impl Subsystem for AssistView {
    /// `core.assistView.answer({ channel, payload? })`, and `core.assistView.itemsChanged({
    /// itemId })` for a push heard off the actor's thread.
    fn call(&self, _: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let me = installed()?;
        match method {
            "answer" => {
                let channel = args.get("channel").and_then(Value::as_str).unwrap_or("");
                if !CHANNELS.contains(&channel)
                    && !super::assist_presses::CHANNELS.contains(&channel)
                    && !super::assist_answers::CHANNELS.contains(&channel)
                    && !super::assist_publish::CHANNELS.contains(&channel)
                    && !super::assist_approve::CHANNELS.contains(&channel)
                    && !super::assist_cards::CHANNELS.contains(&channel)
                {
                    let missing = no_such_method(&format!("core.{NAME}.answer {channel}"));
                    return Some(Box::pin(std::future::ready(Err(missing))));
                }
                let answering = me.answer(channel, args.get("payload"));
                Some(Box::pin(async move { Ok(answering.await) }))
            }
            "itemsChanged" => {
                if let Some(item_id) = args.get("itemId").and_then(Value::as_str) {
                    me.items_changed(item_id);
                }
                Some(Box::pin(std::future::ready(Ok(Value::Null))))
            }
            _ => None,
        }
    }
}

/// How the host installs it with no backend: on the actor, with the store and the supervisor
/// the core made there, after them, and the core's own router for the cards to dispatch into.
pub fn install(
    writer: Arc<Writer>,
    has_window: HasWindow,
    routed: Arc<crate::core::mcp::Routed>,
) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let store = crate::core::supervisor::install::store_on(core, &writer);
            let supervisor: Rc<dyn LiveSupervisor> =
                match crate::core::supervisor::install::installed() {
                    Some(supervisor) => supervisor,
                    None => Rc::new(super::live::Unwired),
                };
            let view = Rc::new(AssistView::new(
                Rc::downgrade(core),
                Arc::clone(&has_window),
                Rc::new(store),
                supervisor,
                Rc::new(SupervisorDrafts),
            ));
            view.set_card_doors(Rc::new(super::assist_cards::RouterDoors(routed)));
            INSTALLED.with(|installed| *installed.borrow_mut() = Some(Rc::clone(&view)));
            view as Rc<dyn Subsystem>
        }),
    )
}

/// The host's watcher (`watchAssistDeltas`): a push the core made, heard as it is made. On the
/// actor, outside a store's read or write, the delta is worked out now, from the view at the
/// moment of the push; anywhere else it is asked of the actor.
pub fn heard_push(core: &CoreHandle, channel: &str, payload: &Value) {
    if let Some(item_id) = heard_here(channel, payload) {
        drop(core.call(
            &format!("core.{NAME}.itemsChanged"),
            json!({ "itemId": item_id }),
        ));
    }
}

/// [`heard_push`]'s half on this thread: the delta worked out and pushed where the view is
/// installed here and no store is held; the chat to ask the actor about otherwise, if any.
pub fn heard_here(channel: &str, payload: &Value) -> Option<String> {
    if channel != "items:changed" {
        return None;
    }
    let item_id = payload.get("itemId").and_then(Value::as_str)?;
    if let Some(view) = installed()
        && !crate::core::store::holding()
    {
        view.items_changed(item_id);
        return None;
    }
    Some(item_id.to_owned())
}

/// The channels on the router, answered on the actor, when the core owns `core` and no backend
/// is spawned; the router unchanged otherwise.
pub fn register(router: Router, owns: &RustOwns, core: &CoreHandle) -> Router {
    if !owns.has(super::OWNER) {
        return router;
    }
    let mut router = router;
    for channel in CHANNELS
        .into_iter()
        .chain(super::assist_presses::CHANNELS)
        .chain(super::assist_answers::CHANNELS)
        .chain(super::assist_publish::CHANNELS)
        .chain(super::assist_approve::CHANNELS)
        .chain(super::assist_cards::CHANNELS)
    {
        let core = core.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            let mut args = Map::new();
            args.insert("channel".into(), Value::String(request.channel.clone()));
            if let Some(payload) = request.payload {
                args.insert("payload".into(), payload);
            }
            let answer = core.call(&format!("core.{NAME}.answer"), Value::Object(args));
            let channel = request.channel;
            Box::pin(async move {
                match answer.await {
                    Ok(answer) => answer,
                    Err(error) => internal_error(&channel, &error),
                }
            })
        });
    }
    router
}
