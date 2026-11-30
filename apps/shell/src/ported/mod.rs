//! The contract channels answered in Rust (rust/MIGRATION.md, phase 3), one route group per
//! module, each registered in [`router`].
//!
//! A ported channel does what its TypeScript registration does (`ipc/handleRequest.ts`): the
//! payload is checked against the contract first and refused in the contract's own words, then
//! answered in the `IpcResult` envelope. Nothing it answers may differ from what the TypeScript
//! handler answers for the same request and the same state, and `tests/ported.rs` holds each
//! group to answers recorded from the TypeScript (`tests/fixtures/ported-*.json`).
//!
//! The TypeScript handlers stay registered in the backend. Calls that do not come from a window
//! (EO's MCP hosts, the assistant) still reach them there, and both sides answer alike.

pub mod agents;
pub mod items;
pub mod knowledge;
pub mod pipelines;
pub mod platform;
pub mod projects;
pub mod runs;
pub mod settings;
pub mod store;

use std::sync::Arc;

use serde_json::{Value, json};

use crate::router::{Answer, Request, Router};

/// Every ported channel.
pub fn router(platform: Arc<dyn platform::Platform>, store: Arc<store::Store>) -> Router {
    let router = platform::register(Router::default(), platform);
    let router = settings::register(router, Arc::clone(&store));
    let router = projects::register(router, Arc::clone(&store));
    let router = items::register(router, Arc::clone(&store));
    let router = runs::register(router, Arc::clone(&store));
    let router = pipelines::register(router, Arc::clone(&store));
    let router = agents::register(router, Arc::clone(&store));
    knowledge::register(router, store)
}

/// A channel's answer: the payload checked by `check`, then `read`, in the envelope.
///
/// A read that fails (a corrupt JSON value, a query SQLite refuses) is answered as
/// `handleIpcRequest` answers a handler that threw, in the packaged build's words. An unpackaged
/// backend says `String(error)` instead, a V8 message this cannot reproduce; the details go to
/// stderr here. It is the one place a ported read's answer can differ, and only on a database
/// the backend could not read either.
pub fn answer<P>(
    request: &Request,
    check: impl FnOnce(Option<&Value>) -> Result<P, Vec<String>>,
    read: impl FnOnce(P) -> Result<Value, String>,
) -> Answer {
    ready(match check(request.payload.as_ref()) {
        Err(issues) => refused(&request.channel, issues),
        Ok(payload) => match read(payload) {
            Ok(data) => ok(data),
            Err(error) => {
                eprintln!("[eo-shell] {} could not be read: {error}", request.channel);
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        },
    })
}

/// [`answer`] for a channel whose payload is `z.void()`.
pub fn answer_void(request: &Request, read: impl FnOnce() -> Result<Value, String>) -> Answer {
    answer(request, check_void, |()| read())
}

/// `{ ok: true, data }`.
pub fn ok(data: Value) -> Value {
    json!({ "ok": true, "data": data })
}

/// The refusal `handleIpcRequest` writes for a payload its contract does not accept.
pub fn refused(channel: &str, issues: Vec<String>) -> Value {
    json!({
        "ok": false,
        "error": {
            "message": format!("Invalid request payload for \"{channel}\""),
            "issues": issues,
        }
    })
}

/// An answer already known.
pub fn ready(value: Value) -> Answer {
    Box::pin(std::future::ready(value))
}

/// The name zod gives a received value in "expected …, received …".
pub fn received(payload: Option<&Value>) -> &'static str {
    match payload {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

/// `z.void()`: only `undefined` passes.
pub fn check_void(payload: Option<&Value>) -> Result<(), Vec<String>> {
    match payload {
        None => Ok(()),
        Some(_) => Err(vec![format!(
            "Invalid input: expected void, received {}",
            received(payload)
        )]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zod_names_each_kind_of_value_as_it_does() {
        let names: Vec<_> = [
            None,
            Some(json!(null)),
            Some(json!(true)),
            Some(json!(1)),
            Some(json!("x")),
            Some(json!([])),
            Some(json!({})),
        ]
        .iter()
        .map(|value| received(value.as_ref()))
        .collect();
        assert_eq!(
            names,
            [
                "undefined",
                "null",
                "boolean",
                "number",
                "string",
                "array",
                "object"
            ]
        );
    }
}
