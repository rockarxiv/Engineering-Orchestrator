//! W8 C2 (rust/W8.md): records, memory and files, answered on the core's actor once it owns
//! `core`.
//!
//! - [`reads`]: `items:earlierComments`, `items:waitSteps`, `mentions:open`, `runs:summary`,
//!   `costs:getDaily` and `guards:runMemory`.
//! - [`memory`]: a person's memory writes and what is read around them — `memory:add`,
//!   `memory:edit`, `memory:retire`, `memory:restore`, `memory:get`,
//!   `memory:restoreConsolidation` — on whichever record holds the scope's project.
//! - [`skills`]: `skills:restoreVersion`, on whichever record holds the skill.
//! - [`comment_delete`]: `comments:delete` (invariant 4), Jira's half through the pack.
//! - [`files`]: the attachment store and the machine's dialogs — `attachments:*`,
//!   `items:addAttachments`, `items:removeAttachment`, `items:exportOutput`,
//!   `dialog:pickDirectory` and `debug:window`.
//!
//! Parity: `apps/desktop/src/main/shell/ported.records.test.ts` records `ported-records.json`
//! through the TypeScript backend's handlers, and `apps/shell/tests/ported/records.rs` replays it.

pub mod comment_delete;
pub mod files;
pub mod memory;
pub mod reads;
pub mod skills;

use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::checks::Checked;
use super::live::{Doors, LiveSupervisor};
use crate::core::machine::Machine;
use crate::core::store::{Outcome, Store};
use crate::core::supervisor::seams::{LocalFuture, Pack};
use crate::ported::{check_void, ok, refused};

/// The channels answered here. Not yet `items:brief`, whose renderers are the pack's (rust/CORE.md,
/// "Where W8 stands (C2)").
pub const CHANNELS: [&str; 26] = [
    "items:earlierComments",
    "items:waitSteps",
    "mentions:open",
    "runs:summary",
    "costs:getDaily",
    "guards:runMemory",
    "memory:add",
    "memory:edit",
    "memory:retire",
    "memory:restore",
    "memory:get",
    "memory:restoreConsolidation",
    "skills:restoreVersion",
    "comments:delete",
    "attachments:stage",
    "attachments:discard",
    "attachments:pick",
    "attachments:preview",
    "attachments:open",
    "attachments:save",
    "attachments:delete",
    "items:addAttachments",
    "items:removeAttachment",
    "items:exportOutput",
    "dialog:pickDirectory",
    "debug:window",
];

/// What the handlers need: the store, the running supervisor's attachment store, the pack (for
/// Jira's half of a comment's delete), the doors (for a moved project's consolidations) and the
/// machine (for its dialogs).
#[derive(Clone)]
pub struct Records {
    pub store: Rc<Store>,
    pub supervisor: Rc<dyn LiveSupervisor>,
    pub pack: Rc<dyn Pack>,
    pub doors: Rc<dyn Doors>,
    pub machine: Arc<dyn Machine>,
}

/// `handleIpcRequest`'s answer to a handler that threw.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

fn now(answer: Outcome<Value>) -> LocalFuture<Outcome<Value>> {
    Box::pin(std::future::ready(answer))
}

fn later(
    answer: impl std::future::Future<Output = Outcome<Value>> + 'static,
) -> LocalFuture<Outcome<Value>> {
    Box::pin(answer)
}

/// `{ itemId: z.string() }` and the like.
fn one(payload: Option<&Value>, key: &str) -> Checked<String> {
    files::one_string(payload, key)
}

/// `channel`'s answer to `payload`, in the envelope; `None` for a channel not held here.
pub fn answer(
    records: &Records,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let store = Rc::clone(&records.store);
    let files = || records.supervisor.attachments();
    let machine = || Arc::clone(&records.machine);
    let later: Checked<LocalFuture<Outcome<Value>>> = match channel {
        "items:earlierComments" => crate::ported::items::earlier_comments_payload(payload)
            .map(|asked| now(reads::earlier_comments(&store, &asked))),
        "items:waitSteps" => crate::ported::items::wait_steps_payload(payload)
            .map(|item| now(reads::wait_steps(&store, &item))),
        "mentions:open" => crate::ported::items::acting_payload(payload)
            .map(|acting| now(reads::open_mentions(&store, &acting))),
        "runs:summary" => crate::ported::runs::check_summary(payload)
            .map(|request| now(reads::runs_summary(&store, &request))),
        "costs:getDaily" => {
            reads::daily_payload(payload).map(|date| now(reads::daily_cost(&store, date)))
        }
        "guards:runMemory" => check_void(payload).map(|()| now(reads::run_memory(&store))),
        "memory:add" | "memory:edit" | "memory:retire" | "memory:restore" => {
            let request = match channel {
                "memory:add" => memory::add_request(payload),
                "memory:edit" => memory::edit_request(payload),
                "memory:retire" => memory::entry_request(payload, "retire"),
                _ => memory::entry_request(payload, "restore"),
            };
            request.map(|request| later(async move { memory::write(&store, request).await }))
        }
        "memory:get" => memory::get_request(payload).map(|id| {
            let doors = Rc::clone(&records.doors);
            later(async move { memory::get(&store, doors.as_ref(), id).await })
        }),
        "memory:restoreConsolidation" => memory::restore_consolidation_request(payload)
            .map(|id| later(async move { memory::restore_consolidation(&store, id).await })),
        "skills:restoreVersion" => skills::check(payload)
            .map(|input| later(async move { skills::restore_version(&store, input).await })),
        "comments:delete" => comment_delete::check(payload).map(|input| {
            let pack = Rc::clone(&records.pack);
            later(comment_delete::delete(store, pack, input))
        }),
        "attachments:stage" => files::stage_payload(payload)
            .map(|(name, data)| now(files::stage(&store, files(), &name, &data))),
        "attachments:discard" => {
            one(payload, "attachmentId").map(|id| now(files::discard_staged(files(), &id)))
        }
        "attachments:pick" => {
            check_void(payload).map(|()| later(files::pick(store, files(), machine())))
        }
        "attachments:preview" => {
            one(payload, "attachmentId").map(|id| now(files::preview(&store, &id)))
        }
        "attachments:open" => {
            one(payload, "attachmentId").map(|id| later(files::open(store, machine(), id)))
        }
        "attachments:save" => {
            one(payload, "attachmentId").map(|id| later(files::save(store, machine(), id)))
        }
        "attachments:delete" => files::attachment_acting_payload(payload)
            .map(|(id, acting)| now(files::delete_attachment(&store, &id, &acting))),
        "items:addAttachments" => files::add_attachments_payload(payload)
            .map(|input| now(files::add_item_attachments(&store, files(), &input))),
        "items:removeAttachment" => files::attachment_acting_payload(payload)
            .map(|(id, acting)| now(files::remove_item_attachment(&store, &id, &acting))),
        "items:exportOutput" => {
            one(payload, "itemId").map(|item| later(files::export_output(store, machine(), item)))
        }
        "dialog:pickDirectory" => files::pick_directory_payload(payload)
            .map(|title| later(files::pick_directory(machine(), title))),
        "debug:window" => {
            check_void(payload).map(|()| now(files::debug_window(&store, &records.machine)))
        }
        _ => return None,
    };
    let channel = channel.to_owned();
    Some(match later {
        Err(issues) => Box::pin(std::future::ready(refused(&channel, issues))),
        Ok(answering) => Box::pin(async move {
            match answering.await {
                Ok(data) => ok(data),
                Err(error) => internal_error(&channel, &error.0),
            }
        }),
    })
}
