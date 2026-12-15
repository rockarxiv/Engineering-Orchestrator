//! Message parser for converting JSON to typed messages

use crate::errors::Result;
use crate::types::messages::Message;

/// Message parser for CLI output
pub struct MessageParser;

impl MessageParser {
    /// Parse a JSON value into a Message, consuming the value
    ///
    /// This never fails. The CLI adds message kinds faster than any SDK does, so a line whose
    /// `type` this crate does not know, or whose payload does not fit the type it has, comes
    /// through as [`Message::Unknown`] with the JSON intact rather than as an error that would
    /// drop it (and, in a stream that stops at its first error, end the stream). The `Result`
    /// is kept so that callers written against the fallible signature still compile.
    pub fn parse(data: serde_json::Value) -> Result<Message> {
        let message = Message::from_value(data);
        if let Message::Unknown(raw) = &message {
            let kind = raw.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if Message::KNOWN_TYPES.contains(&kind) {
                tracing::warn!(
                    message_type = kind,
                    "CLI message did not fit its type; passed through as Message::Unknown"
                );
            } else {
                tracing::debug!(
                    message_type = kind,
                    "unknown CLI message type passed through"
                );
            }
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_type_is_passed_through() {
        let raw = json!({"type": "some_future_event", "uuid": "u1", "payload": {"a": [1, 2]}});
        let message = MessageParser::parse(raw.clone()).unwrap();
        assert_eq!(message, Message::Unknown(raw));
    }

    #[test]
    fn malformed_known_type_is_passed_through() {
        let raw = json!({"type": "assistant", "message": "not an object"});
        let message = MessageParser::parse(raw.clone()).unwrap();
        assert_eq!(message, Message::Unknown(raw));
    }

    #[test]
    fn non_object_is_passed_through() {
        for raw in [json!("text"), json!(42), json!(null), json!([1, 2])] {
            let message = MessageParser::parse(raw.clone()).unwrap();
            assert_eq!(message, Message::Unknown(raw));
        }
    }
}
