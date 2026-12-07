//! W8 LA-1 (rust/W8.md): making and moving items — work filed by an agent or an outside client
//! (`work:submitItem`, `work:submitPlan`, [`submit`]) through the creation door ([`door`]), whose
//! module entry rules the core runs itself on its module host.
//!
//! Parity: `apps/desktop/src/main/shell/ported.making.test.ts` records `ported-making.json`
//! through the TypeScript backend's handlers, and `apps/shell/tests/ported/making.rs` replays it.

pub mod creation;
pub mod door;
pub mod payload;
pub mod submit;

use std::rc::Rc;

use serde_json::{Value, json};

use super::live::LiveSupervisor;
use crate::core::jobs::entry::EntryChecker;
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 2] = ["work:submitItem", "work:submitPlan"];

/// What filing work runs with: the store, the running supervisor (the engine's nudge, where files
/// are kept) and the creation door's module checks, where this core can run them.
#[derive(Clone)]
pub struct Making {
    pub store: Rc<Store>,
    pub supervisor: Rc<dyn LiveSupervisor>,
    pub checker: Option<EntryChecker>,
}

/// `handleIpcRequest`'s answer to a handler that threw.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// `channel`'s answer to `payload`, in the `IpcResult` envelope, when it comes; `None` for a
/// channel not answered here.
pub fn answer_later(
    making: &Making,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let parsed = payload::parse(channel, payload)?;
    let channel = channel.to_owned();
    let input = match parsed {
        Ok(Ok(input)) => input,
        Ok(Err(issues)) => return Some(Box::pin(std::future::ready(refused(&channel, issues)))),
        // Nothing this reads takes zod somewhere the reader does not follow; were it to, the
        // payload is refused as the handler's fault rather than guessed at.
        Err(_) => {
            return Some(Box::pin(std::future::ready(internal_error(
                &channel,
                "the payload could not be read as its schema",
            ))));
        }
    };
    let making = making.clone();
    let answering: LocalFuture<Outcome<Value>> = match channel.as_str() {
        "work:submitItem" => Box::pin(submit::submit_item(making, input)),
        "work:submitPlan" => Box::pin(submit::submit_plan(making, input)),
        _ => return None,
    };
    Some(Box::pin(async move {
        match answering.await {
            Ok(data) => ok(data),
            Err(Thrown(error)) => internal_error(&channel, &error),
        }
    }))
}
