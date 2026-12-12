//! Small pieces of text both turns and events carry, each worded as the TypeScript words it:
//! `providers/attachmentNote.ts`, `providers/toolResult.ts`, and the JavaScript semantics they
//! lean on (UTF-16 lengths and order, `JSON.stringify`).

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

/// `a < b` on two JavaScript strings: by UTF-16 code unit.
pub fn js_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `text.length`, in UTF-16 code units.
pub fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `String.prototype.trim()`: JavaScript's white space and line terminators.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `text.slice(start)` in UTF-16 code units, lossily for a split surrogate pair.
fn js_slice_from(text: &str, start: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().skip(start).collect();
    String::from_utf16_lossy(&units)
}

/// `withAttachmentNote` (`providers/attachmentNote.ts`): what a turn's files are, named and
/// never sent.
pub fn with_attachment_note(text: &str, attachments: Option<&Value>) -> String {
    let list = attachments
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if list.is_empty() {
        return text.to_string();
    }
    let field =
        |attachment: &Value, key: &str| js_string(attachment.get(key).unwrap_or(&Value::Null));
    let metadata: Vec<String> = list
        .iter()
        .map(|a| {
            format!(
                "- ID: {}; name: {}; MIME type: {}; size: {} bytes; origin: {}; synchronization state: {}",
                field(a, "id"),
                field(a, "name"),
                field(a, "mimeType"),
                field(a, "size"),
                field(a, "origin"),
                field(a, "synchronizationState"),
            )
        })
        .collect();
    let note = format!(
        "Attachments (metadata only; use attachment_read for content):\n{}",
        metadata.join("\n")
    );
    if text.is_empty() {
        note
    } else {
        format!("{text}\n\n{note}")
    }
}

/// `String(value)` for the JSON values an attachment carries.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number(n),
        other => other.to_string(),
    }
}

/// A number as JavaScript prints it.
pub fn js_number(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let f = n.as_f64().unwrap_or(0.0);
    if f.fract() == 0.0 && f.abs() < 1e21 {
        return format!("{f:.0}");
    }
    n.to_string()
}

pub const MAX_TOOL_RESULT_CHARS: usize = 4_000;

/// `boundToolOutput`: the tail of a long output, said to be one.
fn bound_tool_output(text: &str) -> (String, bool) {
    let trimmed = js_trim(text);
    let length = js_len(trimmed);
    if length <= MAX_TOOL_RESULT_CHARS {
        return (trimmed.to_string(), false);
    }
    let omitted = length - MAX_TOOL_RESULT_CHARS;
    (
        format!(
            "[... {omitted} earlier characters omitted ...]\n{}",
            js_slice_from(trimmed, omitted)
        ),
        true,
    )
}

/// `toolResultText`: what a tool gave back, as text.
pub fn tool_result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match block {
                Value::String(s) => s.clone(),
                Value::Object(o) => match (o.get("text"), o.get("type")) {
                    (Some(Value::String(text)), _) => text.clone(),
                    (_, Some(Value::String(kind))) => format!("[{kind}]"),
                    _ => String::new(),
                },
                _ => String::new(),
            })
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `toolResultEvent`.
pub fn tool_result_event(
    name: Option<&str>,
    call_id: Option<&Value>,
    ok: bool,
    output: &str,
) -> Value {
    tool_result_event_with(name, call_id, ok, output, None, None)
}

/// `toolResultEvent` with its `status` and `exitCode`, said where the backend reports them.
pub fn tool_result_event_with(
    name: Option<&str>,
    call_id: Option<&Value>,
    ok: bool,
    output: &str,
    status: Option<&str>,
    exit_code: Option<&Value>,
) -> Value {
    let (output, truncated) = bound_tool_output(output);
    let mut event = Map::new();
    event.insert("type".into(), json!("tool_result"));
    if let Some(name) = name {
        event.insert("name".into(), json!(name));
    }
    if let Some(call_id) = call_id.filter(|id| !id.is_null()) {
        event.insert("callId".into(), call_id.clone());
    }
    event.insert("ok".into(), json!(ok));
    event.insert("output".into(), json!(output));
    event.insert("truncated".into(), json!(truncated));
    if let Some(status) = status {
        event.insert("status".into(), json!(status));
    }
    if let Some(code) = exit_code.filter(|c| !c.is_null()) {
        event.insert("exitCode".into(), code.clone());
    }
    Value::Object(event)
}

/// `JSON.stringify(value)` for a value made of strings and arrays: serde_json's escapes are
/// JavaScript's for these.
pub fn json_stringify(value: &Value) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_attachments_as_the_typescript_does() {
        let files = json!([{ "id": "a-1", "kind": "image", "name": "shot.png", "mimeType": "image/png", "size": 8, "origin": "eo", "synchronizationState": "local" }]);
        assert_eq!(
            with_attachment_note("Look.", Some(&files)),
            "Look.\n\nAttachments (metadata only; use attachment_read for content):\n- ID: a-1; name: shot.png; MIME type: image/png; size: 8 bytes; origin: eo; synchronization state: local"
        );
        assert_eq!(with_attachment_note("Look.", None), "Look.");
    }

    #[test]
    fn bounds_a_long_output_to_its_tail() {
        let long = "x".repeat(4_005);
        let event = tool_result_event(Some("Bash"), Some(&json!("c-1")), true, &long);
        assert_eq!(event["truncated"], json!(true));
        assert!(
            event["output"]
                .as_str()
                .is_some_and(|o| o.starts_with("[... 5 earlier characters omitted ...]\n"))
        );
        assert_eq!(
            tool_result_text(&json!([{ "type": "text", "text": "a" }, { "type": "image" }, "b"])),
            "a\n[image]\nb"
        );
    }
}
