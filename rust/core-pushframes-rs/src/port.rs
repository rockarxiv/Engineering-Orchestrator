//! The Rust port of `packages/core/src/pushFrames.ts`: EO's push stream as server-sent events.
//!
//! Every split and slice is at an ASCII character (`\n`, `:`, a space), so UTF-8 byte offsets
//! land on the same characters the original's UTF-16 offsets do.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

/// Port of `parsePushFrame` (`packages/core/src/pushFrames.ts:49`).
pub fn parse_push_frame(frame: String) -> Result<Value, String> {
    let mut event = String::from("message");
    let mut id: Option<String> = None;
    let mut data: Option<String> = None;

    for line in frame.split('\n') {
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let colon = line.find(':');
        let field = colon.map_or(line, |c| &line[..c]);
        let raw = colon.map_or("", |c| &line[c + 1..]);
        // `.replace(/^ /, "")`: one leading space is the format's, not the value's.
        let value = raw.strip_prefix(' ').unwrap_or(raw).to_owned();
        match field {
            "event" => event = value,
            "id" => id = Some(value),
            "data" => {
                data = Some(match data {
                    None => value,
                    Some(before) => format!("{before}\n{value}"),
                });
            }
            _ => {}
        }
    }

    Ok(json!({ "event": event, "id": id, "data": data }))
}

/// Port of `readPushFrames` (`packages/core/src/pushFrames.ts:79`).
pub fn read_push_frames(buffer: String) -> Result<Value, String> {
    // `buffer.replace(/\r\n?/g, "\n")`.
    let normalised = buffer.replace("\r\n", "\n").replace('\r', "\n");
    let mut frames: Vec<String> = Vec::new();
    let mut rest = normalised.as_str();

    while let Some(boundary) = rest.find("\n\n") {
        frames.push(rest[..boundary].to_owned());
        rest = &rest[boundary + 2..];
    }

    Ok(json!({ "frames": frames, "rest": rest }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_accumulates_and_one_space_is_dropped() {
        let out = parse_push_frame("event: board\nid:7\ndata:  a\ndata\n: hb".into()).unwrap();
        assert_eq!(out, json!({ "event": "board", "id": "7", "data": " a\n" }));
    }

    #[test]
    fn comment_only_frame_has_no_data() {
        let out = parse_push_frame(":heartbeat".into()).unwrap();
        assert_eq!(out, json!({ "event": "message", "id": null, "data": null }));
    }

    #[test]
    fn frames_split_on_blank_lines_after_normalising() {
        let out = read_push_frames("a\r\n\r\nb\r\rc\n".into()).unwrap();
        assert_eq!(out, json!({ "frames": ["a", "b"], "rest": "c\n" }));
        let none = read_push_frames("partial".into()).unwrap();
        assert_eq!(none, json!({ "frames": [], "rest": "partial" }));
    }
}
