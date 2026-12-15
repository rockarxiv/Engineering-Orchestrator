//! The Rust port of `apps/desktop/src/main/roles/pipelineRead.ts`: did this run read the
//! pipeline it proposes to replace?
//!
//! A faithful translation: the run's events are read with JS semantics (`eo_js`), so a log
//! the types never promised answers (or throws) as the original does.

#![forbid(unsafe_code)]

/// `mcpToolId`, as `rust/core-agent-capabilities-rs` ports it.
#[path = "../../core-agent-capabilities-rs/src/port.rs"]
pub mod capabilities;

use eo_js::{Js, Kind};
use serde_json::{Value, json};
use std::collections::HashMap;

// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";
/// The read that establishes a graph: `pipeline_get`, and only it.
const PIPELINE_GRAPH_TOOL: &str = "pipeline_get";
/// The screen read, named here only so a refusal can say why it was not enough.
const SCREEN_TOOL: &str = "view_current";
const READ_TOOLS: [&str; 2] = [PIPELINE_GRAPH_TOOL, SCREEN_TOOL];

/// The server and tool of a tool id, or `None` for a whole-server grant or no server.
fn split_tool_id(name: &str) -> Result<Option<(String, String)>, String> {
    let Some(id) = capabilities::mcp_tool_id(name.to_owned(), None)? else {
        return Ok(None);
    };
    let field = |key: &str| id.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(field("server").zip(field("tool")))
}

/// `adminToolOf`: the bare name of a tool EO's administrative server answered.
fn admin_tool(name: &str) -> Result<Option<String>, String> {
    Ok(split_tool_id(name)?
        .filter(|(server, _)| server == ADMIN_MCP_SERVER_NAME)
        .map(|(_, tool)| tool))
}

fn read_tool(name: &str) -> Result<Option<&'static str>, String> {
    Ok(admin_tool(name)?.and_then(|tool| READ_TOOLS.into_iter().find(|read| *read == tool)))
}

/// Port of `pipelineReadToolOf` (`apps/desktop/src/main/roles/pipelineRead.ts:211`).
pub fn pipeline_read_tool_of(name: String) -> Result<Option<Value>, String> {
    Ok(read_tool(&name)?.map(Value::from))
}

/// Port of `adminToolOf` (`apps/desktop/src/main/roles/pipelineRead.ts:226`).
pub fn admin_tool_of(name: String) -> Result<Value, String> {
    Ok(admin_tool(&name)?.map_or(Value::Null, Value::from))
}

/// `typeof value === "object" && value !== null`.
fn is_object(value: &Js<'_>) -> bool {
    matches!(value.kind(), Kind::Array(_) | Kind::Object(_))
}

/// An event's payload as an object: a string is parsed, anything else not an object is `{}`.
fn payload_of(event: &Js<'_>) -> Result<Value, String> {
    let payload = event.destructure("payload")?;
    if let Some(text) = payload.as_string() {
        let parsed = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        return Ok(if is_object(&Js::of(&parsed)) {
            parsed
        } else {
            json!({})
        });
    }
    Ok(if is_object(&payload) {
        payload.to_value()
    } else {
        json!({})
    })
}

/// The pipeline a `pipeline_get` call asked for, or `None` when it named none.
fn pipeline_id_in(args: &Js<'_>) -> Result<Option<String>, String> {
    if !is_object(args) {
        return Ok(None);
    }
    Ok(args
        .get("pipelineId")?
        .as_string()
        .filter(|id| !id.is_empty()))
}

/// `for (const event of events)`: an array's or a `Set`'s elements. A string's characters and
/// a `Map`'s pairs have no `type`, so they are skipped as the original skips them.
fn iterate<'v>(events: &Js<'v>) -> Result<&'v [Value], String> {
    let marker = events
        .input_json()
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1);
    if let Some(items) = marker.and_then(|o| o.get("$set")).and_then(Value::as_array) {
        return Ok(items);
    }
    match (events.input_json(), events.kind()) {
        (Some(Value::Array(a)), _) => Ok(a),
        (_, Kind::String(_)) => Ok(&[]),
        _ if marker.is_some_and(|o| o.contains_key("$map")) => Ok(&[]),
        _ => Err("TypeError: events is not iterable".into()),
    }
}

/// Port of `pipelineReadVerdict` (`apps/desktop/src/main/roles/pipelineRead.ts:296`).
pub fn pipeline_read_verdict(events: Value, pipeline_id: String) -> Result<Value, String> {
    let events = iterate(&Js::of(&events))?;
    let mut answers: HashMap<String, bool> = HashMap::new();
    for event in events.iter().map(Js::of) {
        if !event.get("type")?.is_str("tool_result") {
            continue;
        }
        let payload = payload_of(&event)?;
        let payload = Js::of(&payload);
        if let Some(call_id) = payload.get("callId")?.as_string() {
            let ok = matches!(payload.get("ok")?.kind(), Kind::Bool(true));
            answers.insert(call_id, ok);
        }
    }

    let mut other_board: Option<String> = None;
    let mut read_the_screen = false;

    for event in events.iter().map(Js::of) {
        if !event.get("type")?.is_str("tool_call") {
            continue;
        }
        let payload = payload_of(&event)?;
        let payload = Js::of(&payload);
        let Some(name) = payload.get("name")?.as_string() else {
            continue;
        };
        let Some(tool) = read_tool(&name)? else {
            continue;
        };

        // Asked is not answered. An unpaired call, or one the backend
        // answered with an error, establishes nothing about what the agent
        // was holding when it wrote the graph.
        let call_id = payload.get("callId")?.as_string();
        if call_id.and_then(|id| answers.get(&id).copied()) != Some(true) {
            continue;
        }

        if tool == SCREEN_TOOL {
            read_the_screen = true;
            continue;
        }

        let asked = pipeline_id_in(&payload.get("args")?)?;
        if asked.as_deref() == Some(pipeline_id.as_str()) {
            return Ok(json!({ "kind": "read" }));
        }
        if asked.is_some() {
            other_board = asked;
        }
    }

    // Most specific first: naming the board it actually read is the most
    // useful thing to say, and "you read the screen" beats "you read
    // nothing" for a turn that did.
    Ok(match (other_board, read_the_screen) {
        (Some(what), _) => json!({ "kind": "elsewhere", "what": what }),
        (None, true) => json!({ "kind": "screen" }),
        (None, false) => json!({ "kind": "nothing" }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(seq: u32, name: &str, args: Value, id: &str) -> Value {
        json!({ "seq": seq, "type": "tool_call", "payload": { "name": name, "args": args, "callId": id } })
    }

    fn answer(seq: u32, id: &str, ok: bool) -> Value {
        json!({ "seq": seq, "type": "tool_result", "payload": format!("{{\"callId\":\"{id}\",\"ok\":{ok}}}") })
    }

    fn verdict(events: Value) -> Value {
        pipeline_read_verdict(events, "p1".into()).unwrap()
    }

    #[test]
    fn reads_tool_ids_in_both_spellings() {
        assert_eq!(
            pipeline_read_tool_of("mcp__eo_admin__pipeline_get".into()).unwrap(),
            Some(json!("pipeline_get"))
        );
        assert_eq!(
            pipeline_read_tool_of("eo_admin/view_current".into()).unwrap(),
            Some(json!("view_current"))
        );
        assert_eq!(pipeline_read_tool_of("pipeline_get".into()).unwrap(), None);
        assert_eq!(admin_tool_of("eo_admin/x".into()).unwrap(), json!("x"));
        assert_eq!(admin_tool_of("mcp__eo_admin".into()).unwrap(), Value::Null);
        assert_eq!(admin_tool_of("other/x".into()).unwrap(), Value::Null);
    }

    #[test]
    fn pairs_calls_with_answers_by_call_id() {
        let get = |board: &str, id: &str| {
            call(
                1,
                "mcp__eo_admin__pipeline_get",
                json!({ "pipelineId": board }),
                id,
            )
        };
        assert_eq!(
            verdict(json!([get("p1", "a"), answer(2, "a", true)])),
            json!({ "kind": "read" })
        );
        assert_eq!(
            verdict(json!([get("p1", "a"), answer(2, "a", false)])),
            json!({ "kind": "nothing" })
        );
        assert_eq!(
            verdict(json!([get("p2", "a"), answer(2, "a", true)])),
            json!({ "kind": "elsewhere", "what": "p2" })
        );
        let screen = call(1, "eo_admin/view_current", json!({}), "s");
        assert_eq!(
            verdict(json!({ "$set": [screen, answer(2, "s", true)] })),
            json!({ "kind": "screen" })
        );
        assert_eq!(verdict(json!("text")), json!({ "kind": "nothing" }));
        assert!(pipeline_read_verdict(json!(1), "p1".into()).is_err());
        assert!(pipeline_read_verdict(json!([null]), "p1".into()).is_err());
    }
}
