//! Where a window's contract call goes (rust/MIGRATION.md, phases 3 and 4).
//!
//! The backend moves into Rust one route group at a time. Every `invoke` a window makes asks the
//! [`Router`] of ported channels first; a channel it does not hold is forwarded, unchanged, to the
//! TypeScript backend over the link. When a group is ported its channels are registered in
//! `crate::ported::router` and stop reaching Node, with nothing in the renderer or the link
//! knowing. The seam itself is held by the tests below with a stub channel that exists only
//! there.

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

/// What answers a channel no Rust handler holds: the TypeScript backend, over the link.
pub trait Fallback: Send + Sync {
    fn forward(&self, request: Request) -> Answer;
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

/// The ported channels.
#[derive(Default, Clone)]
pub struct Router {
    handlers: HashMap<String, Entry>,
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

    /// Answers `request`: in Rust when the channel is ported, from `fallback` otherwise.
    pub fn dispatch(&self, request: Request, fallback: &dyn Fallback) -> Answer {
        match self.handlers.get(&request.channel) {
            Some(Entry::Whole(handler)) => handler.handle(request),
            Some(Entry::Partial(handler)) => match handler.handle(&request) {
                Some(answer) => answer,
                None => fallback.forward(request),
            },
            None => fallback.forward(request),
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
}
