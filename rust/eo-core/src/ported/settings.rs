//! Reads of single preferences: `debug:getMode`, `firstRun:state` and `firstRun:tourState`.
//!
//! The TypeScript is `debug/debugMode.ts` (`readDebugMode`) and `firstRun/firstRun.ts`
//! (`firstRunStateCommand`, `tourStateCommand`, `firstRunDone`), over `getSetting`, which answers
//! the stored JSON or the fallback when there is no row. A stored JSON `null` is read as `null`
//! and so, by every check below (`!== null`), as absent.

use std::sync::Arc;

use serde_json::{Value, json};

use super::store::Store;
use super::write::Writer;
use super::{expected, js_trim, object};

use crate::router::{Answer, Request, Router};

const DEBUG_MODE_KEY: &str = "engine.debugMode";
const MODE_KEY: &str = "firstRun.mode";
const DONE_KEY: &str = "firstRun.doneAt";
const INSTALLED_KEY: &str = "firstRun.projectId";
const TOUR_SEEN_KEY: &str = "firstRun.tourSeenAt";
/// `gallery/commands.ts`: the project a template preview made.
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
const ADDRESS_KEY: &str = "firstRun.address";

pub const CHANNELS: [&str; 3] = ["debug:getMode", "firstRun:state", "firstRun:tourState"];

/// The writes: each only writes settings and emits pushes (`debug/debugMode.ts`,
/// `firstRun/firstRun.ts`, and `firstRun:finish`'s registration in `ipc/handlers.ts`), so nothing
/// the backend holds in memory is passed by.
pub const WRITES: [&str; 4] = [
    "debug:setMode",
    "firstRun:setMode",
    "firstRun:tourSeen",
    "firstRun:finish",
];

pub fn register_writes(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let debug = Arc::clone(&writer);
    let debug_store = Arc::clone(&store);
    let mode = Arc::clone(&writer);
    router
        // `setDebugMode`: stored, every window told (`config:changed`), and what is stored now.
        .with("debug:setMode", move |request: Request| -> Answer {
            super::answer(
                &request,
                |payload| {
                    let fields = object(payload)?;
                    match fields.get("enabled") {
                        Some(Value::Bool(enabled)) => Ok(*enabled),
                        other => Err(vec![expected("boolean", other)]),
                    }
                },
                |enabled| {
                    debug.write(|transaction| {
                        debug.set_setting(transaction, DEBUG_MODE_KEY, &Value::Bool(enabled))
                    })?;
                    debug.push("config:changed", json!({}));
                    Ok(json!({ "enabled": debug_store.setting(DEBUG_MODE_KEY)? == Some(Value::Bool(true)) }))
                },
            )
        })
        // `setFirstRunModeCommand`: the mode, and the address when there is one, trimmed.
        .with("firstRun:setMode", move |request: Request| -> Answer {
            super::answer(
                &request,
                |payload| {
                    let fields = object(payload)?;
                    let mut issues = Vec::new();
                    let chosen = match fields.get("mode") {
                        Some(Value::String(mode)) if mode == "solo" || mode == "organisation" => {
                            Some(mode.clone())
                        }
                        _ => {
                            issues.push(
                                "Invalid option: expected one of \"solo\"|\"organisation\"".to_owned(),
                            );
                            None
                        }
                    };
                    let address = match fields.get("address") {
                        None => Some(String::new()),
                        Some(Value::String(address)) => Some(address.clone()),
                        other => {
                            issues.push(expected("string", other));
                            None
                        }
                    };
                    match (chosen, address) {
                        (Some(chosen), Some(address)) if issues.is_empty() => Ok((chosen, address)),
                        _ => Err(issues),
                    }
                },
                |(chosen, address)| {
                    mode.write(|transaction| {
                        mode.set_setting(transaction, MODE_KEY, &Value::String(chosen.clone()))?;
                        let trimmed = js_trim(&address);
                        if !trimmed.is_empty() {
                            mode.set_setting(transaction, ADDRESS_KEY, &Value::String(trimmed.to_owned()))?;
                        }
                        Ok(())
                    })?;
                    Ok(json!({ "mode": chosen }))
                },
            )
        })
        // `finishFirstRunCommand`: written once and never rewritten, then every other reader of
        // "is first run behind this installation" told (`config:changed`, rust/W8.md C3).
        .with("firstRun:finish", {
            let store = Arc::clone(&store);
            let writer = Arc::clone(&writer);
            move |request: Request| -> Answer {
                super::answer_void(&request, || {
                    if !present(store.setting(DONE_KEY)?) {
                        writer.write(|transaction| {
                            writer.set_setting(transaction, DONE_KEY, &json!(writer.now()))
                        })?;
                    }
                    writer.push("config:changed", json!({}));
                    Ok(json!({ "done": true }))
                })
            }
        })
        // `markTourSeenCommand`: written once, like `firstRun.doneAt`.
        .with("firstRun:tourSeen", move |request: Request| -> Answer {
            super::answer_void(&request, || {
                if !present(store.setting(TOUR_SEEN_KEY)?) {
                    writer.write(|transaction| {
                        writer.set_setting(transaction, TOUR_SEEN_KEY, &json!(writer.now()))
                    })?;
                }
                Ok(json!({ "due": false }))
            })
        })
}

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let debug = Arc::clone(&store);
    let first_run = Arc::clone(&store);
    router
        .with("debug:getMode", move |request: Request| -> Answer {
            answer(&request, || {
                Ok(json!({ "enabled": debug.setting(DEBUG_MODE_KEY)? == Some(Value::Bool(true)) }))
            })
        })
        .with("firstRun:state", move |request: Request| -> Answer {
            answer(&request, || {
                let mode = match first_run.setting(MODE_KEY)? {
                    Some(Value::String(mode)) if mode == "solo" || mode == "organisation" => {
                        Value::String(mode)
                    }
                    _ => Value::Null,
                };
                Ok(json!({ "done": first_run_done(&first_run)?, "mode": mode }))
            })
        })
        .with("firstRun:tourState", move |request: Request| -> Answer {
            answer(&request, || {
                let left = present(store.setting(DONE_KEY)?);
                let seen = present(store.setting(TOUR_SEEN_KEY)?);
                Ok(json!({ "due": left && !seen }))
            })
        })
}

/// `getSetting(…, null) !== null`.
fn present(value: Option<Value>) -> bool {
    !matches!(value, None | Some(Value::Null))
}

/// `firstRunDone`: finished, or any project other than the preview's and the one first run
/// installed. The preview counts only while its project exists (`previewProjectId`), which
/// changes nothing here: a project that does not exist is not in the list either.
fn first_run_done(store: &Store) -> Result<bool, String> {
    if present(store.setting(DONE_KEY)?) {
        return Ok(true);
    }
    let preview = store.setting(PREVIEW_PROJECT_KEY)?;
    let installed = store.setting(INSTALLED_KEY)?;
    let is =
        |setting: &Option<Value>, id: &str| matches!(setting, Some(Value::String(it)) if it == id);
    Ok(store
        .project_ids()?
        .iter()
        .any(|id| !is(&preview, id) && !is(&installed, id)))
}

/// A void channel's answer (`super::answer_void`).
fn answer(request: &Request, read: impl FnOnce() -> Result<Value, String>) -> Answer {
    super::answer_void(request, read)
}
