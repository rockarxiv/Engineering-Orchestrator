//! The Rust port of `apps/desktop/src/main/messages/`: who is pressing on a `messages:*` payload.
//!
//! A faithful translation: the payload is read with JS semantics (`eo_js`), so a payload the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::{Value, json};

/// The constant `HANDLED_BY_PERSON` from @eo/core: the person pressing in the Inbox.
fn handled_by_person() -> Value {
    // recorded-literal: the constant HANDLED_BY_PERSON from @eo/core
    json!({ "kind": "person" })
}

/// Port of `messageHandlerOf` (`apps/desktop/src/main/messages/messages.ts:62`).
///
/// Who is pressing, as the door stamped it on a `messages:*` payload (EO-918): the system
/// agent the administrative MCP host named, an outside client the external host marked, or
/// else the person.
pub fn message_handler_of(payload: Value) -> Result<Value, String> {
    let payload = Js::of(&payload);
    let agent_id = payload.get("actingAgentId")?;
    if !agent_id.is_undefined() {
        return Ok(json!({ "kind": "assistant", "agentId": agent_id.to_value() }));
    }
    if payload
        .get("actingMcpClient")?
        .strict_eq(&Js::owned(Value::Bool(true)))
    {
        return Ok(json!({ "kind": "mcp_client" }));
    }
    Ok(handled_by_person())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_wins_over_the_client() {
        let out = message_handler_of(json!({ "actingAgentId": "a1", "actingMcpClient": true }));
        assert_eq!(out, Ok(json!({ "kind": "assistant", "agentId": "a1" })));
    }

    #[test]
    fn a_client_only_when_exactly_true() {
        assert_eq!(
            message_handler_of(json!({ "actingMcpClient": true })),
            Ok(json!({ "kind": "mcp_client" }))
        );
        assert_eq!(
            message_handler_of(json!({ "actingMcpClient": 1 })),
            Ok(json!({ "kind": "person" }))
        );
    }

    #[test]
    fn a_null_agent_id_is_still_an_assistant() {
        assert_eq!(
            message_handler_of(json!({ "actingAgentId": null })),
            Ok(json!({ "kind": "assistant", "agentId": null }))
        );
    }

    #[test]
    fn undefined_reads_as_absent_and_primitives_as_the_person() {
        let undef = eo_js::undefined_value();
        assert_eq!(
            message_handler_of(json!({ "actingAgentId": undef })),
            Ok(json!({ "kind": "person" }))
        );
        assert_eq!(
            message_handler_of(json!(0)),
            Ok(json!({ "kind": "person" }))
        );
    }

    #[test]
    fn a_nullish_payload_throws() {
        assert_eq!(
            message_handler_of(Value::Null),
            Err("TypeError: Cannot read properties of null (reading 'actingAgentId')".into())
        );
        assert!(message_handler_of(eo_js::undefined_value()).is_err());
    }
}
