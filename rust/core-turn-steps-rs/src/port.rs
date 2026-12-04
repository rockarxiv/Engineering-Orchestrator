//! The Rust port of `packages/core/src/turn-steps.ts`: a run's events read as the steps a
//! person scans, and what a person reads for one tool call.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. Text is handled as UTF-16 code
//! units, as JS slices it, so a cut that splits a surrogate pair comes back as JS's string.

#![forbid(unsafe_code)]

use crate::js::utf16_string;
use eo_js::{Js, Kind, is_js_whitespace, number_to_string};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

// recorded-literal: the constant HUMAN_MESSAGE_EVENT from @eo/core
const HUMAN_MESSAGE_EVENT: &str = "human_message";
/// The tools whose call already names the file a following `file_edit` reports.
const EDIT_TOOLS: [&str; 4] = ["Write", "Edit", "MultiEdit", "NotebookEdit"];
const TEXT_LIMIT: usize = 8000;
const OUTPUT_LIMIT: usize = 4000;
const INPUT_LIMIT: usize = 2000;
const LABEL_LIMIT: usize = 120;

type Units = Vec<u16>;

fn units(s: &str) -> Units {
    s.encode_utf16().collect()
}

/// The value's code units when it is a string (`typeof value === "string"`).
fn string_units(value: &Js<'_>) -> Option<Units> {
    match value.kind() {
        Kind::String(u) => Some(u),
        _ => None,
    }
}

fn is_space(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(is_js_whitespace)
}

/// `String.prototype.trim`.
fn trim(text: &[u16]) -> &[u16] {
    let start = text
        .iter()
        .position(|u| !is_space(*u))
        .unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|u| !is_space(*u))
        .map_or(start, |i| i + 1);
    &text[start..end]
}

/// Port of `bounded` (`packages/core/src/turn-steps.ts:224`).
fn bounded(text: &[u16], limit: usize) -> Value {
    if text.len() <= limit {
        return utf16_string(text);
    }
    let mut out = text[..limit].to_vec();
    out.extend(units(&format!(
        "\n… {} more characters",
        text.len() - limit
    )));
    utf16_string(&out)
}

/// Port of `looksLikeJson` (`packages/core/src/turn-steps.ts:228`):
/// `/^```(?:json)?\s*/i` stripped, then `{`.
fn looks_like_json(text: &[u16]) -> bool {
    let mut body = text;
    if let Some(rest) = body.strip_prefix(units("```").as_slice()) {
        body = rest;
        let json = units("json");
        if body.len() >= 4
            && body[..4].iter().zip(&json).all(|(a, b)| {
                u8::try_from(*a).is_ok_and(|a| u16::from(a.to_ascii_lowercase()) == *b)
            })
        {
            body = &body[4..];
        }
        body = &body[body
            .iter()
            .position(|u| !is_space(*u))
            .unwrap_or(body.len())..];
    }
    body.first() == Some(&u16::from(b'{'))
}

/// `for (const each of value)`: arrays, a `Set`'s elements, a string's code points.
fn iterate<'v>(value: &Js<'v>) -> Result<Vec<Js<'v>>, String> {
    if let Some(Value::Object(o)) = value.input_json()
        && o.len() == 1
        && let Some(Value::Array(items)) = o.get("$set")
    {
        return Ok(items.iter().map(Js::of).collect());
    }
    match (value.input_json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(a.iter().map(Js::of).collect()),
        (_, Kind::String(u)) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                Js::owned(c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                ))
            })
            .collect()),
        _ => Err("TypeError: events is not iterable".into()),
    }
}

/// `typeof payload[key] === "string" ? payload[key] : fallback`.
fn text_or(payload: &Js<'_>, key: &str, fallback: &str) -> Result<Units, String> {
    Ok(string_units(&payload.get(key)?).unwrap_or_else(|| units(fallback)))
}

/// `event.payload ?? {}`.
fn payload_of<'e>(event: &'e Js<'_>) -> Result<Js<'e>, String> {
    let payload = event.get("payload")?;
    Ok(if payload.is_nullish() {
        Js::owned(json!({}))
    } else {
        payload
    })
}

/// Port of `turnStepsOf` (`packages/core/src/turn-steps.ts:26`).
pub fn turn_steps_of(events: Value) -> Result<Value, String> {
    let mut steps: Vec<Map<String, Value>> = Vec::new();
    let mut calls_by_id: HashMap<Units, usize> = HashMap::new();
    let step = |kind: &str, seq: &Js<'_>, rest: Value| {
        let mut out = Map::new();
        out.insert("kind".into(), json!(kind));
        out.insert("seq".into(), seq.to_value());
        if let Value::Object(rest) = rest {
            out.extend(rest);
        }
        out
    };
    for event in iterate(&Js::of(&events))? {
        let payload = payload_of(&event)?;
        let kind = event.get("type")?;
        let seq = event.get("seq")?;
        let kind = kind.as_string().unwrap_or_default();
        match kind.as_str() {
            "output" | "reasoning" => {
                let text = string_units(&payload.get("text")?).unwrap_or_default();
                let text = trim(&text);
                if !text.is_empty() && (kind == "reasoning" || !looks_like_json(text)) {
                    let text = bounded(text, TEXT_LIMIT);
                    steps.push(step(
                        if kind == "output" {
                            "text"
                        } else {
                            "reasoning"
                        },
                        &seq,
                        json!({ "text": text }),
                    ));
                }
            }
            "tool_call" => {
                let name = text_or(&payload, "name", "tool")?;
                if is_answer(&name) {
                    continue;
                }
                let call_id = string_units(&payload.get("callId")?);
                let args = payload.get("args")?;
                let label = label_units(&name, &args)?;
                steps.push(step(
                    "tool",
                    &seq,
                    json!({
                        "callId": call_id.as_deref().map_or(Value::Null, utf16_string),
                        "name": utf16_string(&name),
                        "label": utf16_string(&label),
                        "input": input_of(&args),
                        "ok": null,
                        "output": null,
                    }),
                ));
                if let Some(id) = call_id {
                    calls_by_id.insert(id, steps.len() - 1);
                }
            }
            "tool_result" => {
                let call_id = string_units(&payload.get("callId")?);
                let name = text_or(&payload, "name", "tool")?;
                if is_answer(&name) {
                    continue;
                }
                let ok = !payload.get("ok")?.strict_eq(&Js::owned(json!(false)));
                let output = string_units(&payload.get("output")?)
                    .map_or(Value::Null, |o| bounded(&o, OUTPUT_LIMIT));
                match call_id.as_ref().and_then(|id| calls_by_id.get(id)) {
                    Some(&at) => {
                        steps[at].insert("ok".into(), json!(ok));
                        steps[at].insert("output".into(), output);
                    }
                    None => {
                        let label = label_units(&name, &Js::UNDEFINED)?;
                        steps.push(step(
                            "tool",
                            &seq,
                            json!({
                                "callId": call_id.as_deref().map_or(Value::Null, utf16_string),
                                "name": utf16_string(&name),
                                "label": utf16_string(&label),
                                "input": null,
                                "ok": ok,
                                "output": output,
                            }),
                        ));
                    }
                }
            }
            "file_edit" => {
                let Some(path) = string_units(&payload.get("path")?) else {
                    continue;
                };
                let before = seq.to_number() - 1.0;
                let named = steps.iter().any(|s| {
                    let field = |k: &str| Js::opt(s.get(k));
                    field("kind").is_str("tool")
                        && matches!(field("seq").kind(), Kind::Number(n) if n == before)
                        && EDIT_TOOLS.iter().any(|t| field("name").is_str(t))
                        && string_units(&field("input")).is_some_and(|input| {
                            path.is_empty()
                                || input.windows(path.len()).any(|w| w == path.as_slice())
                        })
                });
                if !named {
                    steps.push(step("edit", &seq, json!({ "path": utf16_string(&path) })));
                }
            }
            "error" => {
                let message = text_or(&payload, "message", "The backend reported an error.")?;
                steps.push(step(
                    "error",
                    &seq,
                    json!({ "message": bounded(&message, TEXT_LIMIT) }),
                ));
            }
            HUMAN_MESSAGE_EVENT => {
                let body = text_or(&payload, "body", "")?;
                if payload.get("delivered")?.strict_eq(&Js::owned(json!(true)))
                    && !trim(&body).is_empty()
                {
                    steps.push(step(
                        "steer",
                        &seq,
                        json!({ "text": bounded(&body, TEXT_LIMIT) }),
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(Value::Array(steps.into_iter().map(Value::Object).collect()))
}

/// Port of `answerArgsOf` (`packages/core/src/turn-steps.ts:112`).
pub fn answer_args_of(events: Value) -> Result<Value, String> {
    let events = Js::of(&events);
    let length = events.get("length")?;
    if string_units(&events).is_some() {
        // A string's elements are one-character strings, none of them a tool call.
        return Ok(eo_js::undefined_value());
    }
    let mut index = length.to_number() - 1.0;
    while index >= 0.0 {
        let event = events.get(&number_to_string(index))?;
        index -= 1.0;
        if !event.get("type")?.is_str("tool_call") {
            continue;
        }
        let payload = payload_of(&event)?;
        if string_units(&payload.get("name")?).is_some_and(|name| is_answer(&name)) {
            return Ok(payload.get("args")?.to_value());
        }
    }
    Ok(eo_js::undefined_value())
}

fn is_answer(name: &[u16]) -> bool {
    name == units("StructuredOutput").as_slice()
}

/// Port of `isAnswerTool` (`packages/core/src/turn-steps.ts:123`).
pub fn is_answer_tool(name: String) -> Result<bool, String> {
    Ok(name == "StructuredOutput")
}

/// Port of `toolLabel` (`packages/core/src/turn-steps.ts:137`).
pub fn tool_label(name: String, args: Value) -> Result<Value, String> {
    Ok(utf16_string(&label_units(&units(&name), &Js::of(&args))?))
}

fn label_units(name: &[u16], args: &Js<'_>) -> Result<Units, String> {
    let input = matches!(args.kind(), Kind::Object(_));
    let text = |key: &str| -> Result<Option<Units>, String> {
        Ok(if input {
            string_units(&args.get(key)?).filter(|t| !t.is_empty())
        } else {
            None
        })
    };
    let subject = |verb: &str, value: Option<Units>| -> Units {
        let mut out = units(verb);
        if let Some(value) = value {
            out.push(u16::from(b' '));
            out.extend(one_line(&value));
        }
        out
    };
    let name_str = String::from_utf16(name).unwrap_or_default();
    Ok(match name_str.as_str() {
        "Read" => subject("Read", text("file_path")?),
        "Write" => subject("Wrote", text("file_path")?),
        "Edit" | "MultiEdit" => subject("Edited", text("file_path")?),
        "NotebookEdit" => subject("Edited", text("notebook_path")?),
        "Bash" | "command_execution" => subject("Ran", text("command")?),
        "Grep" => subject("Searched for", text("pattern")?),
        "Glob" => subject("Listed", text("pattern")?),
        "WebFetch" => subject("Fetched", text("url")?),
        "WebSearch" | "web_search" => subject("Searched the web for", text("query")?),
        "Task" | "Agent" => subject("Asked a subagent to", text("description")?),
        "TodoWrite" | "todo_list" => units("Updated the plan"),
        "ToolSearch" => units("Looked up tools"),
        _ => match mcp_parts(name) {
            Some((server, tool)) => [server, &units(" · "), tool].concat(),
            None => name.to_vec(),
        },
    })
}

/// A JS line terminator, which `.` does not match.
fn is_line_terminator(unit: u16) -> bool {
    matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029)
}

/// `/^mcp__(.+?)__(.+)$/.exec(name) ?? /^([^/\s]+)\/(.+)$/.exec(name)`.
fn mcp_parts(name: &[u16]) -> Option<(&[u16], &[u16])> {
    let underscore = u16::from(b'_');
    let mcp = name
        .strip_prefix(units("mcp__").as_slice())
        .filter(|rest| !rest.iter().copied().any(is_line_terminator))
        .and_then(|rest| {
            (1..rest.len())
                .find(|&i| {
                    rest.get(i..i + 2) == Some(&[underscore, underscore][..]) && rest.len() > i + 2
                })
                .map(|i| (&rest[..i], &rest[i + 2..]))
        });
    mcp.or_else(|| {
        let slash = name.iter().position(|u| *u == u16::from(b'/'))?;
        let (server, tool) = (&name[..slash], &name[slash + 1..]);
        let ok = !server.is_empty()
            && !server.iter().copied().any(is_space)
            && !tool.is_empty()
            && !tool.iter().copied().any(is_line_terminator);
        ok.then_some((server, tool))
    })
}

/// Port of `inputOf` (`packages/core/src/turn-steps.ts:208`).
fn input_of(args: &Js<'_>) -> Value {
    match args.kind() {
        Kind::Undefined | Kind::Null => Value::Null,
        Kind::Object(o)
            if o.is_empty()
                || o.len() == 1 && (o.contains_key("$set") || o.contains_key("$map")) =>
        {
            Value::Null
        }
        _ => {
            let mut out = Vec::new();
            write_json(args, 0, &mut out);
            bounded(&out, INPUT_LIMIT)
        }
    }
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `JSON.stringify(value, null, 2)` at `depth`: undefined properties dropped, undefined and
/// non-finite numbers as null, keys in JS property order, a `Set` or `Map` as `{}`.
fn write_json(v: &Js<'_>, depth: usize, out: &mut Units) {
    let push = |out: &mut Units, s: &str| out.extend(s.encode_utf16());
    let items: Vec<(Option<&String>, Js<'_>)> = match v.kind() {
        Kind::Undefined | Kind::Null => return push(out, "null"),
        Kind::Bool(b) => return push(out, if b { "true" } else { "false" }),
        Kind::Number(n) if n.is_finite() => return push(out, &number_to_string(n)),
        Kind::Number(_) => return push(out, "null"),
        Kind::String(u) => return write_string(&u, out),
        Kind::Array(a) => a.iter().map(|x| (None, Js::of(x))).collect(),
        Kind::Object(o) if o.len() == 1 && (o.contains_key("$set") || o.contains_key("$map")) => {
            Vec::new()
        }
        Kind::Object(o) => {
            let mut entries: Vec<_> = o
                .iter()
                .map(|(k, x)| (Some(k), Js::of(x)))
                .filter(|(_, x)| !x.is_undefined())
                .collect();
            entries
                .sort_by_key(|(k, _)| k.and_then(|k| array_index(k)).map_or(u64::MAX, u64::from));
            entries
        }
    };
    let (open, close) = if matches!(v.kind(), Kind::Array(_)) {
        ("[", "]")
    } else {
        ("{", "}")
    };
    push(out, open);
    if !items.is_empty() {
        let inner = "  ".repeat(depth + 1);
        for (i, (k, x)) in items.iter().enumerate() {
            push(out, if i > 0 { ",\n" } else { "\n" });
            push(out, &inner);
            if let Some(k) = k {
                write_string(&units(k), out);
                push(out, ": ");
            }
            write_json(x, depth + 1, out);
        }
        push(out, "\n");
        push(out, &"  ".repeat(depth));
    }
    push(out, close);
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
fn write_string(text: &[u16], out: &mut Units) {
    out.push(u16::from(b'"'));
    for c in char::decode_utf16(text.iter().copied()) {
        let escaped = match c {
            Ok('"') => "\\\"".to_owned(),
            Ok('\\') => "\\\\".to_owned(),
            Ok('\u{8}') => "\\b".to_owned(),
            Ok('\u{c}') => "\\f".to_owned(),
            Ok('\n') => "\\n".to_owned(),
            Ok('\r') => "\\r".to_owned(),
            Ok('\t') => "\\t".to_owned(),
            Ok(c) if u32::from(c) < 0x20 => format!("\\u{:04x}", u32::from(c)),
            Ok(c) => c.to_string(),
            Err(e) => format!("\\u{:04x}", e.unpaired_surrogate()),
        };
        out.extend(escaped.encode_utf16());
    }
    out.push(u16::from(b'"'));
}

/// Port of `oneLine` (`packages/core/src/turn-steps.ts:219`): each `\s+` run as one space.
fn one_line(value: &[u16]) -> Units {
    let mut line: Units = Vec::with_capacity(value.len());
    let mut in_run = false;
    for unit in value {
        if !is_space(*unit) {
            line.push(*unit);
        } else if !in_run {
            line.push(0x20);
        }
        in_run = is_space(*unit);
    }
    let mut line = trim(&line).to_vec();
    if line.len() > LABEL_LIMIT {
        line.truncate(LABEL_LIMIT - 1);
        line.push(0x2026);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_read_as_a_person_would() {
        assert_eq!(
            tool_label("Read".into(), json!({ "file_path": "a.ts" })).unwrap(),
            json!("Read a.ts")
        );
        assert_eq!(
            tool_label("mcp__repo__x".into(), json!(null)).unwrap(),
            json!("repo · x")
        );
        assert_eq!(
            tool_label("repo/x".into(), json!(null)).unwrap(),
            json!("repo · x")
        );
        assert_eq!(
            tool_label("Bash".into(), json!({ "command": " a \n  b " })).unwrap(),
            json!("Ran a b")
        );
    }

    #[test]
    fn results_fold_into_their_calls() {
        let events = json!([
            { "seq": 1, "type": "tool_call", "payload": { "name": "Edit", "callId": "c1", "args": { "file_path": "a.ts" } } },
            { "seq": 2, "type": "file_edit", "payload": { "path": "a.ts" } },
            { "seq": 3, "type": "tool_result", "payload": { "callId": "c1", "ok": true, "output": "done" } },
            { "seq": 4, "type": "output", "payload": { "text": "```json\n{}" } },
        ]);
        let steps = turn_steps_of(events).unwrap();
        assert_eq!(steps.as_array().map(Vec::len), Some(1));
        assert_eq!(steps[0]["output"], json!("done"));
        assert_eq!(steps[0]["input"], json!("{\n  \"file_path\": \"a.ts\"\n}"));
    }

    #[test]
    fn the_answer_is_the_last_structured_call() {
        let events = json!([{ "type": "tool_call", "payload": { "name": "StructuredOutput", "args": { "a": 1 } } }]);
        assert_eq!(answer_args_of(events).unwrap(), json!({ "a": 1 }));
        assert!(answer_args_of(json!(null)).is_err());
    }
}
