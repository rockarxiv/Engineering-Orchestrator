//! User messages a client writes to the CLI's stdin (stream-json input).
//!
//! This is the wire shape of the TypeScript SDK's `SDKUserMessage` as a client sends it:
//!
//! ```json
//! {"type":"user","message":{"role":"user","content":...},"parent_tool_use_id":null,
//!  "session_id":"default","priority":"next","shouldQuery":false}
//! ```
//!
//! `priority` and `shouldQuery` are what make steering work: a message sent with
//! `priority: "next"` while a turn is running is folded into that turn, and
//! `shouldQuery: false` appends it to the transcript without starting a turn of its own if
//! it arrives after the turn ended (it is merged into the next message that does query).
//! Both are omitted from the JSON unless set, so a plain prompt is byte-for-byte what the
//! Python SDK sends.

use crate::errors::{ClaudeError, Result};
use crate::types::messages::UserContentBlock;

/// When the CLI should act on a user message written while a turn may be running: the same
/// type the output side parses `priority` into, so a message read back compares equal.
pub use crate::types::messages::MessagePriority;

/// The content of a user message: a bare string or content blocks.
#[derive(Debug, Clone)]
pub enum UserInputContent {
    /// Plain text, sent as `"content": "<text>"`.
    Text(String),
    /// Content blocks (text and images), sent as `"content": [...]`.
    Blocks(Vec<UserContentBlock>),
}

/// One user message for the CLI's stdin.
///
/// Build one with [`UserInput::text`], [`UserInput::blocks`] or [`UserInput::steering`], adjust
/// it with the `with_*` methods, and send it with
/// [`ClaudeSender::send`](crate::client::ClaudeSender::send).
#[derive(Debug, Clone)]
pub struct UserInput {
    /// What the user says.
    pub content: UserInputContent,
    /// Session id stamped on the message (`"default"` unless set; the CLI keys nothing on it).
    pub session_id: String,
    /// The tool use this message answers, if any (`null` on the wire otherwise).
    pub parent_tool_use_id: Option<String>,
    /// When the CLI should act on the message (`priority`).
    pub priority: Option<MessagePriority>,
    /// `shouldQuery`: `Some(false)` appends without starting a turn.
    pub should_query: Option<bool>,
    /// A client-chosen UUID, so an interrupt receipt or `cancel_async_message` can name it.
    pub uuid: Option<String>,
    /// `client_composed: true`: the CLI delivers the text as written (no `@path` expansion,
    /// no slash-command dispatch).
    pub client_composed: bool,
    /// Any further top-level fields, written as given (they never override the ones above).
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl UserInput {
    /// A message whose content is a plain string.
    pub fn text(text: impl Into<String>) -> Self {
        Self::with_content(UserInputContent::Text(text.into()))
    }

    /// A message made of content blocks. Fails if `blocks` is empty.
    pub fn blocks(blocks: impl Into<Vec<UserContentBlock>>) -> Result<Self> {
        let blocks = blocks.into();
        UserContentBlock::validate_content(&blocks)?;
        Ok(Self::with_content(UserInputContent::Blocks(blocks)))
    }

    /// A steering message for a running turn: one text block, `priority: "next"` and
    /// `shouldQuery: false`, which is what EO's Claude adapter sends (EO-176).
    pub fn steering(text: impl Into<String>) -> Self {
        Self::with_content(UserInputContent::Blocks(vec![UserContentBlock::text(text)]))
            .with_priority(MessagePriority::Next)
            .with_should_query(false)
    }

    fn with_content(content: UserInputContent) -> Self {
        Self {
            content,
            session_id: "default".to_string(),
            parent_tool_use_id: None,
            priority: None,
            should_query: None,
            uuid: None,
            client_composed: false,
            extra: serde_json::Map::new(),
        }
    }

    /// Set the session id.
    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    /// Set the tool use this message answers.
    pub fn with_parent_tool_use_id(mut self, id: impl Into<String>) -> Self {
        self.parent_tool_use_id = Some(id.into());
        self
    }

    /// Set `priority`.
    pub fn with_priority(mut self, priority: MessagePriority) -> Self {
        self.priority = Some(priority);
        self
    }

    /// Set `shouldQuery`.
    pub fn with_should_query(mut self, should_query: bool) -> Self {
        self.should_query = Some(should_query);
        self
    }

    /// Set the message's UUID.
    pub fn with_uuid(mut self, uuid: impl Into<String>) -> Self {
        self.uuid = Some(uuid.into());
        self
    }

    /// Set `client_composed: true`.
    pub fn client_composed(mut self) -> Self {
        self.client_composed = true;
        self
    }

    /// Add a further top-level field (for protocol fields this type does not model yet).
    pub fn with_field(mut self, key: impl Into<String>, value: serde_json::Value) -> Self {
        self.extra.insert(key.into(), value);
        self
    }

    /// The JSON object written to stdin.
    pub fn to_json(&self) -> Result<serde_json::Value> {
        let content = match &self.content {
            UserInputContent::Text(text) => serde_json::Value::String(text.clone()),
            UserInputContent::Blocks(blocks) => serde_json::to_value(blocks).map_err(|e| {
                ClaudeError::Transport(format!("Failed to serialize user message content: {e}"))
            })?,
        };

        let mut object = self.extra.clone();
        object.insert("type".into(), "user".into());
        object.insert(
            "message".into(),
            serde_json::json!({"role": "user", "content": content}),
        );
        object.insert(
            "parent_tool_use_id".into(),
            self.parent_tool_use_id
                .clone()
                .map_or(serde_json::Value::Null, serde_json::Value::String),
        );
        object.insert("session_id".into(), self.session_id.clone().into());
        if let Some(priority) = &self.priority {
            object.insert("priority".into(), priority.as_str().into());
        }
        if let Some(should_query) = self.should_query {
            object.insert("shouldQuery".into(), should_query.into());
        }
        if let Some(uuid) = &self.uuid {
            object.insert("uuid".into(), uuid.clone().into());
        }
        if self.client_composed {
            object.insert("client_composed".into(), true.into());
        }
        Ok(serde_json::Value::Object(object))
    }
}

impl From<&str> for UserInput {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

impl From<String> for UserInput {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_text_matches_python_sdk_shape() {
        let value = UserInput::text("hi").to_json().unwrap();
        assert_eq!(
            value,
            json!({
                "type": "user",
                "message": {"role": "user", "content": "hi"},
                "parent_tool_use_id": null,
                "session_id": "default"
            })
        );
    }

    #[test]
    fn steering_carries_priority_and_should_query() {
        let value = UserInput::steering("also check the tests")
            .with_session_id("")
            .to_json()
            .unwrap();
        assert_eq!(
            value,
            json!({
                "type": "user",
                "message": {"role": "user", "content": [{"type": "text", "text": "also check the tests"}]},
                "parent_tool_use_id": null,
                "session_id": "",
                "priority": "next",
                "shouldQuery": false
            })
        );
    }

    #[test]
    fn extra_fields_never_override_modelled_ones() {
        let value = UserInput::text("x")
            .with_field("type", json!("assistant"))
            .with_field("origin", json!({"kind": "eo"}))
            .with_uuid("u-1")
            .client_composed()
            .to_json()
            .unwrap();
        assert_eq!(value["type"], "user");
        assert_eq!(value["origin"]["kind"], "eo");
        assert_eq!(value["uuid"], "u-1");
        assert_eq!(value["client_composed"], true);
    }

    #[test]
    fn empty_blocks_are_refused() {
        assert!(UserInput::blocks(Vec::<UserContentBlock>::new()).is_err());
    }
}
