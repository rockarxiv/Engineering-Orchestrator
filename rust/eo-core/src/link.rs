//! The link's wire format (apps/shell/LINK.md): one JSON object per line, in both directions.
//!
//! Pure: encoding and decoding only. What the shell does with a message is `backend.rs` and
//! `shell.rs`; this module is what both sides of the pipe agree a line means, and its tests are
//! the codec's.
//!
//! The one subtlety is `payload`. The renderer can pass `undefined`, which JSON cannot spell, and
//! the contract tells it apart from `null` (a channel taking `z.void()` refuses a `null`). The
//! link keeps them apart by presence: an absent `payload` key is `undefined`, a `null` one is
//! `null`. So every payload here is an `Option<Value>` where `None` is *absent* and
//! `Some(Value::Null)` is a JSON `null`, and serde's habit of reading `null` as `None` is undone
//! by `present`.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// Reads a key that is there, even when it is `null`, as `Some`. With `#[serde(default)]`, an
/// absent key is `None`.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// What `hello.keychain` carries (apps/shell/LINK.md, "The keychain").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Keychain {
    pub scheme: &'static str,
    pub v10: Option<String>,
    pub v11: Option<String>,
    pub backend: String,
    pub available: bool,
}

/// The shell's windows' state, as `hello.window` and the `state` event carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub full_screen: bool,
    pub canvas: bool,
    pub online: bool,
}

/// The first line, exactly once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub user_data_path: String,
    pub version: String,
    pub is_packaged: bool,
    pub resources_path: Option<String>,
    pub platform: &'static str,
    pub keychain: Keychain,
    pub window: WindowState,
    /// The subsystems Rust owns this launch (`crate::core::owns`), sorted; empty while
    /// nothing has moved.
    pub rust_owns: Vec<String>,
}

/// Why the shell is asking before it closes something (`closeRequested.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseKind {
    /// The person closed the main window.
    Window,
    /// The person, or the OS, asked the app to quit.
    Quit,
}

/// A line the shell writes.
#[derive(Debug, Clone, PartialEq)]
pub enum ToBackend {
    Hello(Box<Hello>),
    Invoke {
        id: u64,
        window: String,
        channel: String,
        payload: Option<Value>,
    },
    Reply {
        id: u64,
        outcome: Result<Value, String>,
    },
    CloseRequested {
        id: u64,
        kind: CloseKind,
    },
    Wake,
    State {
        window: WindowState,
        main_window: bool,
    },
    NotificationClicked {
        id: i64,
    },
    /// A push a write made in Rust caused (src/ported), for the backend to emit as its own.
    Pushed {
        channel: String,
        payload: Value,
        /// The newest comment the core had been told of when it pushed (S13b,
        /// `Relay::comment_heard`): what the push can announce of the backend's writes. `None`
        /// before any, and for a push no core made.
        heard: Option<String>,
    },
    /// Something a write made in Rust caused that the backend's own listeners and engine must
    /// hear (`ipc/shellEffects.ts`), as they would after one of its own writes.
    Effect {
        effect: Value,
    },
    /// A question a handler answered in Rust asks of the backend's memory
    /// (`ipc/shellAnswers.ts`); answered by `answered`.
    Ask {
        id: u64,
        question: String,
        args: Value,
    },
}

impl ToBackend {
    /// The line, without its newline.
    pub fn encode(&self) -> String {
        let mut line = Map::new();
        let mut put = |key: &str, value: Value| {
            line.insert(key.to_owned(), value);
        };
        match self {
            Self::Hello(hello) => {
                put("t", "hello".into());
                if let Ok(Value::Object(fields)) = serde_json::to_value(hello) {
                    for (key, value) in fields {
                        put(&key, value);
                    }
                }
            }
            Self::Invoke {
                id,
                window,
                channel,
                payload,
            } => {
                put("t", "invoke".into());
                put("id", (*id).into());
                put("window", window.as_str().into());
                put("channel", channel.as_str().into());
                if let Some(payload) = payload {
                    put("payload", payload.clone());
                }
            }
            Self::Reply { id, outcome } => {
                put("t", "reply".into());
                put("id", (*id).into());
                match outcome {
                    Ok(value) => put("value", value.clone()),
                    Err(error) => put("error", error.as_str().into()),
                }
            }
            Self::CloseRequested { id, kind } => {
                put("t", "event".into());
                put("name", "closeRequested".into());
                put("id", (*id).into());
                put("kind", serde_json::to_value(kind).unwrap_or(Value::Null));
            }
            Self::Wake => {
                put("t", "event".into());
                put("name", "wake".into());
            }
            Self::State {
                window,
                main_window,
            } => {
                put("t", "event".into());
                put("name", "state".into());
                put("fullScreen", window.full_screen.into());
                put("canvas", window.canvas.into());
                put("online", window.online.into());
                put("mainWindow", (*main_window).into());
            }
            Self::NotificationClicked { id } => {
                put("t", "event".into());
                put("name", "notificationClicked".into());
                put("id", (*id).into());
            }
            Self::Pushed {
                channel,
                payload,
                heard,
            } => {
                put("t", "event".into());
                put("name", "pushed".into());
                put("channel", channel.as_str().into());
                put("payload", payload.clone());
                if let Some(heard) = heard {
                    put("heard", heard.as_str().into());
                }
            }
            Self::Effect { effect } => {
                put("t", "event".into());
                put("name", "effect".into());
                put("effect", effect.clone());
            }
            Self::Ask { id, question, args } => {
                put("t", "ask".into());
                put("id", (*id).into());
                put("question", question.as_str().into());
                put("args", args.clone());
            }
        }
        Value::Object(line).to_string()
    }
}

/// A line the backend writes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum FromBackend {
    Ready,
    Decided {
        id: u64,
        prevented: bool,
    },
    Result {
        id: u64,
        result: Value,
    },
    Push {
        channel: String,
        #[serde(default, deserialize_with = "present")]
        payload: Option<Value>,
    },
    Call {
        id: u64,
        method: String,
        #[serde(default)]
        args: Value,
    },
    /// What a write the backend made caused (`ShellEffectSchema`), for the core's subscribers
    /// (`crate::core::bus`) to hear as the backend's own listeners heard it.
    Effect {
        #[serde(default)]
        effect: Value,
    },
    /// The answer to an `ask`: `value`, or `error` when the backend could not answer.
    Answered {
        id: u64,
        #[serde(default)]
        value: Value,
        #[serde(default)]
        error: Option<String>,
    },
}

/// A line that is not one of the backend's.
#[derive(Debug)]
pub struct BadLine(pub String);

impl std::fmt::Display for BadLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromBackend {
    pub fn decode(line: &str) -> Result<Self, BadLine> {
        serde_json::from_str(line.trim_end_matches(['\r', '\n']))
            .map_err(|error| BadLine(error.to_string()))
    }
}

/// A window's `invoke`, as the init script sends it to `eo_invoke`: the payload with whether it
/// was there at all, since a Tauri command's arguments are JSON and cannot say `undefined`.
pub fn renderer_payload(payload: Value, has_payload: bool) -> Option<Value> {
    has_payload.then_some(payload)
}

/// A push as the init script's `__EO_PUSH__` reads it: `payload` absent when the backend sent
/// none, so a subscriber is handed `undefined`.
pub fn push_message(channel: &str, payload: Option<&Value>) -> Value {
    let mut message = Map::new();
    message.insert("channel".to_owned(), channel.into());
    if let Some(payload) = payload {
        message.insert("payload".to_owned(), payload.clone());
    }
    Value::Object(message)
}

/// A value as a JavaScript expression for `eval`. JSON is one, except that some engines still
/// refuse a raw U+2028 or U+2029 inside a string literal.
pub fn js_literal(value: &Value) -> String {
    value
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// The arguments of a `call`, read leniently: a missing or mistyped field is the default the
/// Electron platform would have used.
pub struct Args<'a>(pub &'a Value);

impl Args<'_> {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }
    pub fn string(&self, key: &str) -> String {
        self.str(key).unwrap_or_default().to_owned()
    }
    pub fn bool(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn i64(&self, key: &str) -> Option<i64> {
        self.0.get(key).and_then(Value::as_i64)
    }
    pub fn strings(&self, key: &str) -> Vec<String> {
        self.0
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Electron's `FileFilter[]`: `{ name, extensions }`.
    pub fn filters(&self) -> Vec<(String, Vec<String>)> {
        self.0
            .get("filters")
            .and_then(Value::as_array)
            .map(|filters| {
                filters
                    .iter()
                    .map(|filter| {
                        (
                            Args(filter).string("name"),
                            Args(filter).strings("extensions"),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// An `IpcResult` that is the shell's own failure rather than the backend's answer: the same
/// envelope, so the renderer reads it as it reads every other refusal.
pub fn ipc_error(message: impl Into<String>) -> Value {
    serde_json::json!({ "ok": false, "error": { "message": message.into() } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(line: &ToBackend) -> Value {
        serde_json::from_str(&line.encode()).expect("the shell writes JSON")
    }

    #[test]
    fn an_invoke_without_a_payload_has_no_payload_key() {
        let line = ToBackend::Invoke {
            id: 7,
            window: "main".into(),
            channel: "items:list".into(),
            payload: None,
        };
        assert_eq!(
            parsed(&line),
            json!({ "t": "invoke", "id": 7, "window": "main", "channel": "items:list" })
        );
        assert!(!line.encode().contains("payload"));
    }

    #[test]
    fn an_invoke_with_null_keeps_null() {
        let line = ToBackend::Invoke {
            id: 1,
            window: "canvas".into(),
            channel: "x".into(),
            payload: Some(Value::Null),
        };
        assert_eq!(parsed(&line)["payload"], Value::Null);
        assert!(line.encode().contains("\"payload\":null"));
    }

    #[test]
    fn the_renderer_payload_is_absent_only_when_it_was_undefined() {
        assert_eq!(renderer_payload(Value::Null, false), None);
        assert_eq!(renderer_payload(Value::Null, true), Some(Value::Null));
        assert_eq!(
            renderer_payload(json!({ "a": 1 }), true),
            Some(json!({ "a": 1 }))
        );
    }

    #[test]
    fn hello_carries_every_field_link_md_names() {
        let hello = Hello {
            user_data_path: "/home/me/.config/EO".into(),
            version: "0.3.0".into(),
            is_packaged: false,
            resources_path: None,
            platform: "linux",
            keychain: Keychain {
                scheme: "linux",
                v10: Some("abc=".into()),
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            window: WindowState {
                full_screen: false,
                canvas: false,
                online: true,
            },
            rust_owns: vec!["jobs".into()],
        };
        assert_eq!(
            parsed(&ToBackend::Hello(Box::new(hello))),
            json!({
                "t": "hello",
                "userDataPath": "/home/me/.config/EO",
                "version": "0.3.0",
                "isPackaged": false,
                "resourcesPath": null,
                "platform": "linux",
                "keychain": { "scheme": "linux", "v10": "abc=", "v11": null, "backend": "basic_text", "available": false },
                "window": { "fullScreen": false, "canvas": false, "online": true },
                "rustOwns": ["jobs"]
            })
        );
    }

    #[test]
    fn events_and_replies_are_spelled_as_link_md_spells_them() {
        assert_eq!(
            parsed(&ToBackend::CloseRequested {
                id: 9,
                kind: CloseKind::Quit
            }),
            json!({ "t": "event", "name": "closeRequested", "id": 9, "kind": "quit" })
        );
        assert_eq!(
            parsed(&ToBackend::CloseRequested {
                id: 2,
                kind: CloseKind::Window
            })["kind"],
            json!("window")
        );
        assert_eq!(
            parsed(&ToBackend::Wake),
            json!({ "t": "event", "name": "wake" })
        );
        assert_eq!(
            parsed(&ToBackend::State {
                window: WindowState {
                    full_screen: true,
                    canvas: false,
                    online: true
                },
                main_window: true
            }),
            json!({ "t": "event", "name": "state", "fullScreen": true, "canvas": false, "online": true, "mainWindow": true })
        );
        assert_eq!(
            parsed(&ToBackend::NotificationClicked { id: 4 }),
            json!({ "t": "event", "name": "notificationClicked", "id": 4 })
        );
        assert_eq!(
            parsed(&ToBackend::Ask {
                id: 7,
                question: "sectionLock".into(),
                args: json!({ "channel": "agents:save", "payload": null })
            }),
            json!({ "t": "ask", "id": 7, "question": "sectionLock", "args": { "channel": "agents:save", "payload": null } })
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"answered","id":7,"value":null}"#).ok(),
            Some(FromBackend::Answered {
                id: 7,
                value: Value::Null,
                error: None
            })
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"answered","id":8,"error":"no answer"}"#).ok(),
            Some(FromBackend::Answered {
                id: 8,
                value: Value::Null,
                error: Some("no answer".into())
            })
        );
        assert_eq!(
            parsed(&ToBackend::Pushed {
                channel: "items:changed".into(),
                payload: json!({ "itemIds": ["a"] }),
                heard: None,
            }),
            json!({ "t": "event", "name": "pushed", "channel": "items:changed", "payload": { "itemIds": ["a"] } })
        );
        assert_eq!(
            parsed(&ToBackend::Pushed {
                channel: "items:changed".into(),
                payload: json!({ "itemId": "a" }),
                heard: Some("c".into()),
            }),
            json!({ "t": "event", "name": "pushed", "channel": "items:changed", "payload": { "itemId": "a" }, "heard": "c" })
        );
        assert_eq!(
            parsed(&ToBackend::Reply {
                id: 3,
                outcome: Ok(json!("/home/me/src/thing"))
            }),
            json!({ "t": "reply", "id": 3, "value": "/home/me/src/thing" })
        );
        assert_eq!(
            parsed(&ToBackend::Reply {
                id: 3,
                outcome: Ok(Value::Null)
            }),
            json!({ "t": "reply", "id": 3, "value": null })
        );
        assert_eq!(
            parsed(&ToBackend::Reply {
                id: 3,
                outcome: Err("message".into())
            }),
            json!({ "t": "reply", "id": 3, "error": "message" })
        );
    }

    #[test]
    fn every_backend_line_decodes() {
        assert_eq!(
            FromBackend::decode(r#"{"t":"ready"}"#).ok(),
            Some(FromBackend::Ready)
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"decided","id":9,"prevented":true}"#).ok(),
            Some(FromBackend::Decided {
                id: 9,
                prevented: true
            })
        );
        assert_eq!(
            FromBackend::decode(
                "{\"t\":\"result\",\"id\":7,\"result\":{\"ok\":true,\"data\":[]}}\n"
            )
            .ok(),
            Some(FromBackend::Result {
                id: 7,
                result: json!({ "ok": true, "data": [] })
            })
        );
        assert_eq!(
            FromBackend::decode(
                r#"{"t":"call","id":3,"method":"pickDirectory","args":{"title":"Choose a folder"}}"#
            )
            .ok(),
            Some(FromBackend::Call {
                id: 3,
                method: "pickDirectory".into(),
                args: json!({ "title": "Choose a folder" })
            })
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"call","id":5,"method":"core.test.echo","args":{"a":1}}"#)
                .ok(),
            Some(FromBackend::Call {
                id: 5,
                method: "core.test.echo".into(),
                args: json!({ "a": 1 })
            })
        );
        assert_eq!(
            FromBackend::decode(
                r#"{"t":"effect","effect":{"kind":"stateChanged","promptly":false}}"#
            )
            .ok(),
            Some(FromBackend::Effect {
                effect: json!({ "kind": "stateChanged", "promptly": false })
            })
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"call","id":4,"method":"quit"}"#).ok(),
            Some(FromBackend::Call {
                id: 4,
                method: "quit".into(),
                args: Value::Null
            })
        );
    }

    #[test]
    fn a_push_keeps_absent_apart_from_null() {
        assert_eq!(
            FromBackend::decode(r#"{"t":"push","channel":"push:a"}"#).ok(),
            Some(FromBackend::Push {
                channel: "push:a".into(),
                payload: None
            })
        );
        assert_eq!(
            FromBackend::decode(r#"{"t":"push","channel":"push:a","payload":null}"#).ok(),
            Some(FromBackend::Push {
                channel: "push:a".into(),
                payload: Some(Value::Null)
            })
        );
        assert_eq!(push_message("push:a", None), json!({ "channel": "push:a" }));
        assert_eq!(
            push_message("push:a", Some(&Value::Null)),
            json!({ "channel": "push:a", "payload": null })
        );
    }

    #[test]
    fn a_result_keeps_its_keys_in_the_order_the_backend_wrote_them() {
        let line = r#"{"t":"result","id":1,"result":{"ok":true,"data":{"z":1,"a":2}}}"#;
        let Ok(FromBackend::Result { result, .. }) = FromBackend::decode(line) else {
            panic!("a result line");
        };
        assert_eq!(result.to_string(), r#"{"ok":true,"data":{"z":1,"a":2}}"#);
    }

    #[test]
    fn what_is_not_a_backend_line_is_said_so() {
        assert!(FromBackend::decode("hello").is_err());
        assert!(FromBackend::decode(r#"{"t":"nonsense"}"#).is_err());
        assert!(FromBackend::decode(r#"{"t":"result","result":{}}"#).is_err());
    }

    #[test]
    fn a_js_literal_survives_line_separators() {
        let literal = js_literal(&json!({ "text": "a\u{2028}b\u{2029}c" }));
        assert!(!literal.contains('\u{2028}') && !literal.contains('\u{2029}'));
        assert_eq!(literal, r#"{"text":"a\u2028b\u2029c"}"#);
    }

    #[test]
    fn call_arguments_read_as_electron_would_default_them() {
        let args = json!({ "title": "Pick", "multiple": true, "filters": [{ "name": "Images", "extensions": ["png", "jpg"] }] });
        let args = Args(&args);
        assert_eq!(args.string("title"), "Pick");
        assert!(args.bool("multiple"));
        assert!(!args.bool("absent"));
        assert_eq!(
            args.filters(),
            vec![(
                "Images".to_owned(),
                vec!["png".to_owned(), "jpg".to_owned()]
            )]
        );
        assert_eq!(Args(&Value::Null).filters(), vec![]);
    }
}
