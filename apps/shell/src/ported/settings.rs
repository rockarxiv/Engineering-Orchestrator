//! Reads of single preferences: `debug:getMode`, `firstRun:state` and `firstRun:tourState`.
//!
//! The TypeScript is `debug/debugMode.ts` (`readDebugMode`) and `firstRun/firstRun.ts`
//! (`firstRunStateCommand`, `tourStateCommand`, `firstRunDone`), over `getSetting`, which answers
//! the stored JSON or the fallback when there is no row. A stored JSON `null` is read as `null`
//! and so, by every check below (`!== null`), as absent.

use std::sync::Arc;

use serde_json::{Value, json};

use super::store::Store;
use super::{check_void, ok, ready, refused};
use crate::router::{Answer, Request, Router};

const DEBUG_MODE_KEY: &str = "engine.debugMode";
const MODE_KEY: &str = "firstRun.mode";
const DONE_KEY: &str = "firstRun.doneAt";
const INSTALLED_KEY: &str = "firstRun.projectId";
const TOUR_SEEN_KEY: &str = "firstRun.tourSeenAt";
/// `gallery/commands.ts`: the project a template preview made.
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";

pub const CHANNELS: [&str; 3] = ["debug:getMode", "firstRun:state", "firstRun:tourState"];

pub fn register(router: Router, store: Arc<dyn Store>) -> Router {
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
                Ok(json!({ "done": first_run_done(first_run.as_ref())?, "mode": mode }))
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
fn first_run_done(store: &dyn Store) -> Result<bool, String> {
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

/// A void channel's answer, or the error `handleIpcRequest` gives a handler that threw. A read
/// the database refuses (a corrupt JSON value, a query SQLite fails) is that, in the packaged
/// build's words. An unpackaged backend says `String(error)` instead, a V8 message this cannot
/// reproduce; the details go to stderr here. It is the one place these channels' answers can
/// differ, and only on a database the backend could not read either.
fn answer(request: &Request, read: impl FnOnce() -> Result<Value, String>) -> Answer {
    ready(match check_void(request.payload.as_ref()) {
        Err(issues) => refused(&request.channel, issues),
        Ok(()) => match read() {
            Ok(data) => ok(data),
            Err(error) => {
                eprintln!("[eo-shell] {} could not be read: {error}", request.channel);
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        },
    })
}
