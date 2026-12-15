//! Where a window's contract call goes (rust/MIGRATION.md, phases 3 and 4).
//!
//! The backend moves into Rust one route group at a time. Every `invoke` a window makes asks the
//! [`Router`] of ported channels first; a channel it does not hold is forwarded, unchanged, to the
//! TypeScript backend over the link. When a group is ported its channels are registered in
//! `crate::ported::router` and stop reaching Node, with nothing in the renderer or the link
//! knowing. The seam itself is held by the tests below with a stub channel that exists only
//! there.
//!
//! ## The door (`ipc/handleRequest.ts`, rust/W8.md M1a)
//!
//! Every channel answered here goes through one door before its handler runs, as every TypeScript
//! handler goes through `handleIpcRequest`, whichever door the call came in by:
//!
//! - **What only a door may say is the door's.** A window's call ([`Router::dispatch`]) has the
//!   three stamps a door puts on a payload taken off (`withActingAgent(channel, payload,
//!   undefined)`: [`DOOR_STAMPS`]), so a renderer is never an agent, an outside MCP client, or a
//!   grant to read files by path on its own say-so. A tool's call, stamped by EO's own MCP host
//!   (`dispatchAs`), keeps them ([`Router::dispatch_stamped`]); which handlers may read them is
//!   the MCP host's to decide (`core::mcp::Routed`), so no stamp reaches a handler that would
//!   read the call as the person's (invariant 11).
//! - **The section lock, before the payload is read** ([`Door`]): a channel a published section
//!   locks (`SECTION_LOCKED_CHANNELS`) is refused in the section's words whatever was sent, by
//!   both doors, before the handler sees it. Asked only of a lockable channel, so a channel no
//!   section locks costs nothing.
//! - The payload's own check, and the envelope, stay each handler's (`ported::answer`), since
//!   each holds its channel's schema.
//!
//! A channel no Rust handler holds is forwarded unchanged: the backend's own door does all of
//! this for it.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

/// A future that answers with an `IpcResult` envelope (`{ ok: true, data }` or
/// `{ ok: false, error }`), the same shape whichever side answered.
pub type Answer = Pin<Box<dyn Future<Output = Value> + Send + 'static>>;

/// One contract call, as a window made it.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Which window asked: `main`, `canvas` or `debug`.
    pub window: String,
    pub channel: String,
    /// `None` when the renderer passed `undefined` (see `link.rs`).
    pub payload: Option<Value>,
}

/// A channel answered in Rust.
///
/// It is handed the raw payload, as the TypeScript `dispatchIpc` is, and is responsible for the
/// same things a TypeScript handler's registration is: validating the payload against the
/// contract, and answering in the envelope rather than failing.
pub trait Handler: Send + Sync {
    fn handle(&self, request: Request) -> Answer;
}

impl<F> Handler for F
where
    F: Fn(Request) -> Answer + Send + Sync,
{
    fn handle(&self, request: Request) -> Answer {
        self(request)
    }
}

/// The three keys only a door may put on a payload (`ACTING_AGENT_KEY`, `PATHS_FROM_KEY`,
/// `ACTING_MCP_CLIENT_KEY`), which a window's door takes off whatever was sent.
pub const DOOR_STAMPS: [&str; 3] = ["actingAgentId", "pathsFrom", "actingMcpClient"];

/// `withActingAgent(channel, payload, undefined)`: an object's payload without the keys only a
/// door may stamp; any other payload (an array, a string, `null`, nothing) as it came.
pub fn as_the_person(payload: Option<Value>) -> Option<Value> {
    match payload {
        Some(Value::Object(mut fields)) => {
            for stamp in DOOR_STAMPS {
                fields.shift_remove(stamp);
            }
            Some(Value::Object(fields))
        }
        other => other,
    }
}

/// Whether a published section can lock `channel` (`lockedSectionsFor(channel)` is not empty).
pub fn lockable(channel: &str) -> bool {
    core_sections_rs::port::locked_sections_for(channel.to_owned())
        .is_ok_and(|sections| !sections.is_empty())
}

/// What the door's lock answers: the section-locked refusal, `None` when nothing locks this write,
/// or why it could not be asked.
pub type Locked = Pin<Box<dyn Future<Output = Result<Option<Value>, String>> + Send + 'static>>;

/// `HandleIpcRequestOptions.sectionLock`: whether a published section locks this write, asked
/// with the payload as it came (before anything has read it), and only of a [`lockable`] channel.
pub trait Door: Send + Sync {
    fn section_lock(&self, channel: &str, payload: Option<&Value>) -> Locked;
}

/// What answers a channel no Rust handler holds: the TypeScript backend, over the link, or,
/// where no backend is spawned, the refusal ([`Refusal`]).
pub trait Fallback: Send + Sync {
    fn forward(&self, request: Request) -> Answer;

    /// What a [`PartialHandler`] handed back for this request: forwarded as an unheld channel is,
    /// unless the fallback says otherwise.
    fn declined(&self, request: Request) -> Answer {
        self.forward(request)
    }
}

/// The fallback where no Node backend is spawned (rust/W8.md, L1): nothing is forwarded, since
/// nothing is there to answer, and the window is told so in the contract's error shape
/// (`{ ok: false, error: { message } }`), in words that name the channel. A launch with a kill
/// switch set spawns the backend and forwards as before.
pub struct Refusal;

impl Fallback for Refusal {
    fn forward(&self, request: Request) -> Answer {
        let refused = not_answered(&request.channel);
        Box::pin(std::future::ready(refused))
    }

    fn declined(&self, request: Request) -> Answer {
        let refused = declined_here(&request.channel);
        Box::pin(std::future::ready(refused))
    }
}

/// How to bring the backend back, for a person reading a refusal.
const BRING_NODE_BACK: &str = "Starting EO with EO_RUST=off brings that backend back to answer it.";

/// A channel nothing holds, where no backend is spawned: with no pack installed it is the
/// missing pack's (as `missingPackRefusal` says of a step), and otherwise one this launch has no
/// answer for.
pub fn not_answered(channel: &str) -> Value {
    let message = if crate::pack::installed().is_empty() {
        format!(
            "No pack is installed, so nothing answers \"{channel}\". EO's core knows how to schedule work, dispatch it and record what happened; a pack's own screens and what they ask for come from the pack. Install one and this works from here."
        )
    } else {
        format!(
            "EO could not answer \"{channel}\": this launch runs without EO's Node backend, and nothing in it answers that request, so nothing was done. {BRING_NODE_BACK}"
        )
    };
    serde_json::json!({ "ok": false, "error": { "message": message } })
}

/// A request a channel's handler hands back, where no backend is spawned to take it.
pub fn declined_here(channel: &str) -> Value {
    let message = format!(
        "EO could not answer this \"{channel}\" request: it is one only EO's Node backend answers, and this launch runs without it, so nothing was done. {BRING_NODE_BACK}"
    );
    serde_json::json!({ "ok": false, "error": { "message": message } })
}

/// A channel answered in Rust for some requests and by the backend for the rest: `None` hands
/// the request, unchanged, to the backend. For a channel whose handler is a database write in
/// most cases and something only the backend can do in a few (a message copied from the
/// organisation's record, which is answered there).
pub trait PartialHandler: Send + Sync {
    fn handle(&self, request: &Request) -> Option<Answer>;
}

impl<F> PartialHandler for F
where
    F: Fn(&Request) -> Option<Answer> + Send + Sync,
{
    fn handle(&self, request: &Request) -> Option<Answer> {
        self(request)
    }
}

#[derive(Clone)]
enum Entry {
    Whole(Arc<dyn Handler>),
    Partial(Arc<dyn PartialHandler>),
}

/// The ported channels, and the door in front of them.
#[derive(Default, Clone)]
pub struct Router {
    handlers: HashMap<String, Entry>,
    /// The section lock; none answers every write as unlocked (a test's router).
    door: Option<Arc<dyn Door>>,
}

impl Router {
    /// Adds a channel. A second registration of the same channel replaces the first.
    pub fn with(mut self, channel: impl Into<String>, handler: impl Handler + 'static) -> Self {
        self.handlers
            .insert(channel.into(), Entry::Whole(Arc::new(handler)));
        self
    }

    /// Adds a channel answered in Rust only when `handler` answers (see [`PartialHandler`]).
    pub fn with_partial(
        mut self,
        channel: impl Into<String>,
        handler: impl PartialHandler + 'static,
    ) -> Self {
        self.handlers
            .insert(channel.into(), Entry::Partial(Arc::new(handler)));
        self
    }

    /// The same router with `door` asked for the section lock before a lockable channel's
    /// handler runs.
    #[must_use]
    pub fn with_door(mut self, door: Arc<dyn Door>) -> Self {
        self.door = Some(door);
        self
    }

    /// Whether `channel` is answered in Rust.
    pub fn holds(&self, channel: &str) -> bool {
        self.handlers.contains_key(channel)
    }

    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }

    /// A window's call: in Rust when the channel is ported, through the door with the door's
    /// stamps taken off; from `fallback`, unchanged, otherwise (the backend's door takes them off
    /// there), and so is what a partial handler hands back.
    pub fn dispatch(&self, request: Request, fallback: &dyn Fallback) -> Answer {
        if !self.holds(&request.channel) {
            return fallback.forward(request);
        }
        let unchanged = matches!(self.handlers.get(&request.channel), Some(Entry::Partial(_)))
            .then(|| request.clone());
        let request = Request {
            payload: as_the_person(request.payload),
            ..request
        };
        self.through_door(request, unchanged, fallback)
    }

    /// A call EO's own MCP host stamped (`dispatchAs`): in Rust when the channel is ported,
    /// through the door with the stamps as the host put them; from `fallback` otherwise.
    pub fn dispatch_stamped(&self, request: Request, fallback: &dyn Fallback) -> Answer {
        if !self.holds(&request.channel) {
            return fallback.forward(request);
        }
        self.through_door(request, None, fallback)
    }

    /// `handleIpcRequest` up to the handler: the section lock first, then the handler, which
    /// checks the payload against its contract itself. What a partial handler declines goes to
    /// `fallback` as `unchanged`, where given.
    fn through_door(
        &self,
        request: Request,
        unchanged: Option<Request>,
        fallback: &dyn Fallback,
    ) -> Answer {
        let lock = match &self.door {
            Some(door) if lockable(&request.channel) => {
                Some(door.section_lock(&request.channel, request.payload.as_ref()))
            }
            _ => None,
        };
        let answer = match self.handlers.get(&request.channel) {
            Some(Entry::Whole(handler)) => {
                let Some(lock) = lock else {
                    return handler.handle(request);
                };
                let handler = Arc::clone(handler);
                return Box::pin(async move {
                    match refused(&request.channel, lock).await {
                        Some(refusal) => refusal,
                        None => handler.handle(request).await,
                    }
                });
            }
            // A partial handler decides from the request alone; what it hands back, the
            // backend answers behind its own door.
            Some(Entry::Partial(handler)) => match handler.handle(&request) {
                Some(answer) => answer,
                None => return fallback.declined(unchanged.unwrap_or(request)),
            },
            None => return fallback.forward(request),
        };
        let Some(lock) = lock else {
            return answer;
        };
        let channel = request.channel;
        Box::pin(async move {
            match refused(&channel, lock).await {
                Some(refusal) => refusal,
                None => answer.await,
            }
        })
    }
}

/// The lock's refusal, or `None` to go on. A lock that could not be asked is answered as
/// `handleIpcRequest` answers a throw in the packaged build, and nothing is written.
async fn refused(channel: &str, lock: Locked) -> Option<Value> {
    match lock.await {
        Ok(refusal) => refusal,
        Err(error) => {
            eprintln!("[eo-core] {channel} could not ask the section lock: {error}");
            Some(serde_json::json!({ "ok": false, "error": { "message": "Internal error" } }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    /// A fallback that records what reached it, standing in for the link.
    #[derive(Default)]
    struct Recorded(Mutex<Vec<Request>>);

    impl Fallback for Recorded {
        fn forward(&self, request: Request) -> Answer {
            let channel = request.channel.clone();
            if let Ok(mut seen) = self.0.lock() {
                seen.push(request);
            }
            Box::pin(async move {
                json!({ "ok": true, "data": { "answeredBy": "node", "channel": channel } })
            })
        }
    }

    /// The test-only ported channel: echoes the window and payload back.
    fn ping(request: Request) -> Answer {
        Box::pin(async move {
            json!({ "ok": true, "data": { "answeredBy": "rust", "window": request.window, "payload": request.payload } })
        })
    }

    fn request(channel: &str, payload: Option<Value>) -> Request {
        Request {
            window: "main".into(),
            channel: channel.into(),
            payload,
        }
    }

    fn block_on(answer: Answer) -> Value {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(answer)
    }

    #[test]
    fn a_channel_no_handler_holds_reaches_the_backend_unchanged() {
        let fallback = Recorded::default();
        let answer = block_on(
            Router::default().dispatch(request("items:list", Some(json!({ "a": 1 }))), &fallback),
        );
        assert_eq!(
            answer,
            json!({ "ok": true, "data": { "answeredBy": "node", "channel": "items:list" } })
        );
        assert_eq!(
            fallback.0.lock().expect("lock").as_slice(),
            &[request("items:list", Some(json!({ "a": 1 })))]
        );
    }

    #[test]
    fn where_no_backend_is_spawned_what_is_not_answered_here_is_refused_by_name() {
        let router = Router::default().with("shell:ping", ping).with_partial(
            "shell:maybe",
            |request: &Request| {
                (request.payload == Some(json!("here"))).then(|| ping(request.clone()))
            },
        );
        // A channel nothing holds: with no pack installed (this crate composes none), the
        // missing pack's refusal, naming it.
        let unheld = block_on(router.dispatch(request("jira:connect", None), &Refusal));
        assert_eq!(unheld["ok"], false);
        let message = unheld["error"]["message"].as_str().expect("a message");
        assert!(
            message.starts_with("No pack is installed, so nothing answers \"jira:connect\"."),
            "{message}"
        );
        assert_eq!(unheld, not_answered("jira:connect"));
        // What a partial handler hands back is refused in its own words, naming the channel.
        let declined = block_on(router.dispatch(request("shell:maybe", None), &Refusal));
        assert_eq!(declined, declined_here("shell:maybe"));
        assert!(
            declined["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("\"shell:maybe\"")
                    && message.contains("EO_RUST=off"))
        );
        // And what is answered here is answered as before.
        let answered =
            block_on(router.dispatch(request("shell:maybe", Some(json!("here"))), &Refusal));
        assert_eq!(answered["data"]["answeredBy"], "rust");
        // The error is the contract's shape, with nothing beside the message.
        assert_eq!(
            declined["error"].as_object().map(|error| error.len()),
            Some(1)
        );
    }

    #[test]
    fn a_ported_channel_is_answered_in_rust_and_never_forwarded() {
        let router = Router::default().with("shell:ping", ping);
        let fallback = Recorded::default();
        let answer = block_on(router.dispatch(request("shell:ping", Some(Value::Null)), &fallback));
        assert_eq!(
            answer,
            json!({ "ok": true, "data": { "answeredBy": "rust", "window": "main", "payload": null } })
        );
        assert!(fallback.0.lock().expect("lock").is_empty());
        assert!(router.holds("shell:ping"));
    }

    #[test]
    fn beside_a_ported_channel_the_rest_still_falls_back() {
        let router = Router::default().with("shell:ping", ping);
        let fallback = Recorded::default();
        let answer = block_on(router.dispatch(request("projects:list", None), &fallback));
        assert_eq!(answer["data"]["answeredBy"], "node");
        assert_eq!(
            fallback.0.lock().expect("lock").as_slice(),
            &[request("projects:list", None)]
        );
    }

    #[test]
    fn a_partial_channel_answers_what_it_can_and_hands_the_rest_to_the_backend() {
        let router = Router::default().with_partial("shell:maybe", |request: &Request| {
            (request.payload == Some(json!("mine")))
                .then(|| -> Answer { Box::pin(async { json!({ "ok": true, "data": "rust" }) }) })
        });
        let fallback = Recorded::default();
        let mine =
            block_on(router.dispatch(request("shell:maybe", Some(json!("mine"))), &fallback));
        assert_eq!(mine["data"], "rust");
        let theirs =
            block_on(router.dispatch(request("shell:maybe", Some(json!("theirs"))), &fallback));
        assert_eq!(theirs["data"]["answeredBy"], "node");
        assert_eq!(
            fallback.0.lock().expect("lock").as_slice(),
            &[request("shell:maybe", Some(json!("theirs")))]
        );
    }

    #[test]
    fn a_ported_handler_sees_undefined_apart_from_null() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let router = Router::default().with("shell:ping", move |request: Request| -> Answer {
            if let Ok(mut seen) = record.lock() {
                seen.push(request.payload);
            }
            Box::pin(async { json!({ "ok": true }) })
        });
        let fallback = Recorded::default();
        block_on(router.dispatch(request("shell:ping", None), &fallback));
        block_on(router.dispatch(request("shell:ping", Some(Value::Null)), &fallback));
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            &[None, Some(Value::Null)]
        );
    }

    // ── The door (rust/W8.md M1a) ──

    /// Every channel a door was asked of, with the payload it was asked with.
    type Asked = Arc<Mutex<Vec<(String, Option<Value>)>>>;

    /// A door that locks what it is told to, and records every channel it was asked of.
    struct Locking {
        refuse: Option<Result<Value, String>>,
        asked: Asked,
    }

    impl Door for Locking {
        fn section_lock(&self, channel: &str, payload: Option<&Value>) -> Locked {
            if let Ok(mut asked) = self.asked.lock() {
                asked.push((channel.to_owned(), payload.cloned()));
            }
            let answer = match &self.refuse {
                None => Ok(None),
                Some(Ok(refusal)) => Ok(Some(refusal.clone())),
                Some(Err(error)) => Err(error.clone()),
            };
            Box::pin(async move { answer })
        }
    }

    fn locking(refuse: Option<Result<Value, String>>) -> (Arc<dyn Door>, Asked) {
        let asked = Asked::default();
        let door = Locking {
            refuse,
            asked: Arc::clone(&asked),
        };
        (Arc::new(door), asked)
    }

    fn refusal() -> Value {
        json!({ "ok": false, "error": { "code": "section-locked", "message": "managed", "lock": { "locked": true } } })
    }

    /// A ported handler that records each payload it is run with.
    fn recording(router: Router, channel: &str) -> (Router, Arc<Mutex<Vec<Option<Value>>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let router = router.with(channel, move |request: Request| -> Answer {
            if let Ok(mut seen) = record.lock() {
                seen.push(request.payload.clone());
            }
            Box::pin(async move { json!({ "ok": true, "data": request.payload }) })
        });
        (router, seen)
    }

    fn stamped() -> Value {
        json!({ "pipelineId": "p", "actingAgentId": "a", "pathsFrom": "a", "actingMcpClient": "c" })
    }

    #[test]
    fn a_window_call_has_the_doors_stamps_taken_off_before_its_handler_sees_it() {
        let (router, seen) = recording(Router::default(), "shell:ping");
        let fallback = Recorded::default();
        block_on(router.dispatch(request("shell:ping", Some(stamped())), &fallback));
        block_on(router.dispatch(request("shell:ping", Some(json!("text"))), &fallback));
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            &[Some(json!({ "pipelineId": "p" })), Some(json!("text"))]
        );
    }

    #[test]
    fn a_call_the_mcp_host_stamped_keeps_its_stamps() {
        let (router, seen) = recording(Router::default(), "shell:ping");
        let fallback = Recorded::default();
        block_on(router.dispatch_stamped(request("shell:ping", Some(stamped())), &fallback));
        assert_eq!(seen.lock().expect("lock").as_slice(), &[Some(stamped())]);
    }

    #[test]
    fn a_window_call_no_handler_holds_reaches_the_backend_with_its_stamps_for_its_door() {
        let fallback = Recorded::default();
        block_on(Router::default().dispatch(request("items:list", Some(stamped())), &fallback));
        assert_eq!(
            fallback.0.lock().expect("lock").as_slice(),
            &[request("items:list", Some(stamped()))]
        );
    }

    #[test]
    fn a_locked_channel_is_refused_before_its_handler_runs_by_either_door() {
        let (door, asked) = locking(Some(Ok(refusal())));
        let (router, seen) = recording(Router::default(), "pipeline:save");
        let router = router.with_door(door);
        let fallback = Recorded::default();
        let window =
            block_on(router.dispatch(request("pipeline:save", Some(stamped())), &fallback));
        let tool =
            block_on(router.dispatch_stamped(request("pipeline:save", Some(json!(7))), &fallback));
        assert_eq!(window, refusal());
        assert_eq!(tool, refusal());
        assert!(seen.lock().expect("lock").is_empty());
        assert!(fallback.0.lock().expect("lock").is_empty());
        // The lock reads the payload as the handler would have: a window's without the stamps.
        assert_eq!(
            asked.lock().expect("lock").as_slice(),
            &[
                (
                    "pipeline:save".to_owned(),
                    Some(json!({ "pipelineId": "p" }))
                ),
                ("pipeline:save".to_owned(), Some(json!(7))),
            ]
        );
    }

    #[test]
    fn an_unlocked_channel_reaches_its_handler() {
        let (door, asked) = locking(None);
        let (router, seen) = recording(Router::default(), "pipeline:save");
        let router = router.with_door(door);
        let answer =
            block_on(router.dispatch(request("pipeline:save", None), &Recorded::default()));
        assert_eq!(answer, json!({ "ok": true, "data": null }));
        assert_eq!(seen.lock().expect("lock").as_slice(), &[None]);
        assert_eq!(asked.lock().expect("lock").len(), 1);
    }

    #[test]
    fn a_channel_no_section_locks_never_asks_the_door() {
        let (door, asked) = locking(Some(Ok(refusal())));
        let (router, _) = recording(Router::default(), "shell:ping");
        let router = router.with_door(door);
        let answer = block_on(router.dispatch(request("shell:ping", None), &Recorded::default()));
        assert_eq!(answer, json!({ "ok": true, "data": null }));
        assert!(asked.lock().expect("lock").is_empty());
        assert!(!lockable("shell:ping"));
        assert!(lockable("skills:restoreVersion"));
    }

    #[test]
    fn a_lock_that_could_not_be_asked_writes_nothing() {
        let (door, _) = locking(Some(Err("the backend is gone".to_owned())));
        let (router, seen) = recording(Router::default(), "agents:save");
        let router = router.with_door(door);
        let answer = block_on(router.dispatch(request("agents:save", None), &Recorded::default()));
        assert_eq!(
            answer,
            json!({ "ok": false, "error": { "message": "Internal error" } })
        );
        assert!(seen.lock().expect("lock").is_empty());
    }

    #[test]
    fn a_channel_no_handler_holds_is_the_backends_door_to_lock() {
        let (door, asked) = locking(Some(Ok(refusal())));
        let router = Router::default().with_door(door);
        let fallback = Recorded::default();
        let answer = block_on(router.dispatch(request("gallery:use", None), &fallback));
        assert_eq!(answer["data"]["answeredBy"], "node");
        assert!(asked.lock().expect("lock").is_empty());
    }

    #[test]
    fn what_a_partial_handler_declines_reaches_the_backend_as_the_window_sent_it() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let router = Router::default().with_partial("shell:maybe", move |request: &Request| {
            if let Ok(mut seen) = record.lock() {
                seen.push(request.payload.clone());
            }
            None
        });
        let fallback = Recorded::default();
        block_on(router.dispatch(request("shell:maybe", Some(stamped())), &fallback));
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            &[Some(json!({ "pipelineId": "p" }))]
        );
        assert_eq!(
            fallback.0.lock().expect("lock").as_slice(),
            &[request("shell:maybe", Some(stamped()))]
        );
    }
}
