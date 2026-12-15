//! The contract channels answered in Rust (rust/MIGRATION.md, phase 3), one route group per
//! module, each registered in [`router`].
//!
//! A ported channel does what its TypeScript registration does (`ipc/handleRequest.ts`): the
//! payload is checked against the contract first and refused in the contract's own words, then
//! answered in the `IpcResult` envelope. Nothing it answers may differ from what the TypeScript
//! handler answers for the same request and the same state, and `apps/shell/tests/ported.rs` holds each
//! group to answers recorded from the TypeScript (`apps/shell/tests/fixtures/ported-*.json`).
//!
//! The TypeScript handlers stay registered in the backend. Calls that do not come from a window
//! (EO's MCP hosts, the assistant) still reach them there, and both sides answer alike.

pub mod agents;
pub mod agents_writes;
pub mod connector_oauth;
pub mod connectors;
pub mod fast_uri;
pub mod items;
pub mod items_writes;
pub mod jobs;
pub mod js;
pub mod knowledge;
pub mod knowledge_writes;
pub mod operations_writes;
pub mod pipelines;
pub mod pipelines_writes;
pub mod platform;
pub mod projects;
pub mod projects_writes;
pub mod registry;
pub mod runs;
pub mod secrets;
pub mod settings;
pub mod store;
pub mod url_parse;
pub mod workspaces;
pub mod write;

/// `JSON.stringify(value, null, 2)`, for a file EO writes for another program (W8 LF-1): here
/// rather than reached through `agents_writes`, which a module that writes nothing to the
/// database should not name (`core/mcp/tests.rs`).
pub(crate) use agents_writes::js_pretty;

use std::sync::Arc;

use serde_json::{Value, json};

use crate::router::{Answer, Request, Router};

/// Every ported channel.
pub fn router(
    platform: Arc<dyn platform::Platform>,
    store: Arc<store::Store>,
    writer: Arc<write::Writer>,
    secrets: Arc<secrets::Secrets>,
    prompts: std::path::PathBuf,
) -> Router {
    let router = platform::register(Router::default(), platform);
    let router = settings::register(router, Arc::clone(&store));
    let router = agents::register_detailed(router, Arc::clone(&store), prompts.clone());
    let router =
        agents_writes::register_prompted(router, Arc::clone(&store), Arc::clone(&writer), prompts);
    let router = settings::register_writes(router, Arc::clone(&store), Arc::clone(&writer));
    let router = projects::register(router, Arc::clone(&store));
    let router = items::register(router, Arc::clone(&store));
    let router = runs::register(router, Arc::clone(&store));
    let router = pipelines::register(router, Arc::clone(&store));
    let router = agents::register(router, Arc::clone(&store));
    let router = knowledge::register(router, Arc::clone(&store));
    let router = items_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = projects_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = pipelines_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = agents_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = knowledge_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = operations_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = jobs::register(router, Arc::clone(&store), Arc::clone(&writer));
    let router = workspaces::register(
        router,
        Arc::clone(&store),
        Arc::clone(&writer),
        Arc::clone(&secrets),
    );
    let router = connectors::register(
        router,
        Arc::clone(&store),
        Arc::clone(&writer),
        Arc::clone(&secrets),
    );
    secrets::register(router, store, writer, secrets)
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

/// `z.object(…)`'s first check: the payload is an object, or zod's one issue for what it is.
pub fn object(payload: Option<&Value>) -> Result<&serde_json::Map<String, Value>, Vec<String>> {
    match payload {
        Some(Value::Object(fields)) => Ok(fields),
        other => Err(vec![format!(
            "Invalid input: expected object, received {}",
            received(other)
        )]),
    }
}

/// zod's issue for a field of the wrong kind: `expected boolean, received number`.
pub fn expected(kind: &str, value: Option<&Value>) -> String {
    format!(
        "Invalid input: expected {kind}, received {}",
        received(value)
    )
}

/// `String.prototype.trim`: JavaScript's WhiteSpace and LineTerminator, which are not Rust's
/// `char::is_whitespace` (JavaScript trims U+FEFF and keeps U+0085; Rust does the opposite).
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// JavaScript's `\s`: its WhiteSpace and LineTerminator.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_as_javascript_does() {
        assert_eq!(js_trim("\u{feff} a \u{3000}"), "a");
        assert_eq!(js_trim("\u{85}a\u{85}"), "\u{85}a\u{85}");
        assert_eq!(js_trim("\u{2028}\t"), "");
    }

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
