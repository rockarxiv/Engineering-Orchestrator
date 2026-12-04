//! The Rust port of `packages/core/src/live-output.ts`: what to show while an agent is still
//! writing.
//!
//! A faithful translation. Strings are worked on as UTF-16 code units, as JS indexes them, and
//! `JSON.parse` is a small parser over those units with JSON's own rules (lone surrogate escapes
//! included), since only the shape of the parsed value is ever read.

#![forbid(unsafe_code)]

use eo_js::is_js_whitespace;
use serde_json::Value;

type Units = Vec<u16>;

/// Port of `liveMessageOf` (`packages/core/src/live-output.ts:23`).
pub fn live_message_of(chunks: Vec<String>) -> Result<String, String> {
    let inside = message_inside(&chunks.concat());
    // Not JSON at all: shown as written, blocks separated.
    Ok(inside.map_or_else(|| chunks.join("\n\n"), |u| String::from_utf16_lossy(&u)))
}

/// Port of `answerWrittenPastMessage` (`packages/core/src/live-output.ts:76`).
pub fn answer_written_past_message(chunks: Vec<String>) -> Result<Value, String> {
    let raw = chunks.concat();
    let text = unfenced(&raw);
    if !text.starts_with('{') {
        return Ok(Value::Null);
    }
    if json_parse(text).is_some() {
        return Ok(Value::Null); // complete: nothing more is being written
    }
    Ok(match message_span(text) {
        Some((_, true)) => Value::from(raw.encode_utf16().count()),
        _ => Value::Null,
    })
}

const WS: fn(char) -> bool = is_js_whitespace;

/// `raw.trim().replace(/^```(?:json)?\s*/i, "").replace(/```$/, "").trim()`.
fn unfenced(raw: &str) -> &str {
    let mut text = raw.trim_matches(WS);
    if let Some(rest) = text.strip_prefix("```") {
        // `/i` without `u`: only ASCII letters fold.
        let json_word = rest
            .get(..4)
            .is_some_and(|w| w.eq_ignore_ascii_case("json"));
        text = (if json_word { &rest[4..] } else { rest }).trim_start_matches(WS);
    }
    text.strip_suffix("```").unwrap_or(text).trim_matches(WS)
}

/// `messageInside`: the `message` inside a structured result, however much of it exists.
fn message_inside(raw: &str) -> Option<Units> {
    let text = unfenced(raw);
    if !text.starts_with('{') {
        return None;
    }
    Some(match json_parse(text) {
        // `unwrapOutcome`, then the message when it is a string.
        Some(value) => match unwrap_outcome(value) {
            JVal::Obj(fields) => match fields.into_iter().find(|(k, _)| *k == utf16("message")) {
                Some((_, JVal::Str(s))) => s,
                _ => Units::new(),
            },
            // Valid JSON with no message: not something to put on screen.
            _ => Units::new(),
        },
        None => message_span(text).map(|(body, _)| body).unwrap_or_default(),
    })
}

/// `unwrapOutcome` from `./schemas/clarification.js`.
fn unwrap_outcome(raw: JVal) -> JVal {
    match raw {
        JVal::Obj(mut fields) if fields.len() == 1 && fields[0].0 == utf16("outcome") => {
            fields.pop().map_or(JVal::Other, |(_, v)| v)
        }
        other => other,
    }
}

fn utf16(s: &str) -> Units {
    s.encode_utf16().collect()
}

/// `messageSpan`: the decoded body of a still-written object's message, and whether its
/// closing quote has arrived.
fn message_span(text: &str) -> Option<(Units, bool)> {
    // `/"message"\s*:\s*"/.exec(text)`: the first `"message"` the rest of the pattern follows.
    let start = text.match_indices("\"message\"").find_map(|(at, key)| {
        let rest = text[at + key.len()..]
            .trim_start_matches(WS)
            .strip_prefix(':')?;
        let rest = rest.trim_start_matches(WS).strip_prefix('"')?;
        Some(text.len() - rest.len())
    })?; // still writing the wrapper; there is nothing to say yet

    let b = text.as_bytes();
    let mut end = start;
    while end < b.len() {
        match b[end] {
            // An escape and whatever it escapes, including a quote (one code point here: the
            // second unit of a pair is never a quote or a backslash).
            b'\\' => end += 1 + text[end + 1..].chars().next().map_or(1, char::len_utf8),
            b'"' => break,
            _ => end += 1,
        }
    }
    let body = &text[start..end.min(b.len())];
    Some((decode_string_body(body), end < b.len()))
}

/// `decodeStringBody`: the body of a JSON string as the text it denotes, the tail trimmed by up
/// to six code units when it cuts an escape in half. A cut inside a surrogate pair never parses
/// where the longer cut did not, so only code point boundaries are tried.
fn decode_string_body(body: &str) -> Units {
    let mut units = body.encode_utf16().count();
    let floor = units.saturating_sub(6);
    let mut cuts = body.char_indices().rev().map(|(i, c)| (i, c.len_utf16()));
    let mut cut = body.len();
    while units >= floor {
        let mut p = Parser {
            s: &body[..cut],
            i: 0,
        };
        if let Some(s) = p.string_body().filter(|_| p.i == cut) {
            return s;
        }
        let Some((i, n)) = cuts.next() else { break };
        (cut, units) = (i, units - n);
    }
    Units::new()
}

/// The parts of a parsed JSON value this module reads.
enum JVal {
    Obj(Vec<(Units, JVal)>),
    Str(Units),
    Other,
}

/// `JSON.parse(text)`, or `None` where it throws.
fn json_parse(text: &str) -> Option<JVal> {
    let mut p = Parser { s: text, i: 0 };
    let v = p.value()?;
    p.ws();
    (p.i == text.len()).then_some(v)
}

struct Parser<'s> {
    s: &'s str,
    i: usize,
}

impl Parser<'_> {
    fn eat(&mut self, c: u8) -> bool {
        let hit = self.s.as_bytes().get(self.i) == Some(&c);
        self.i += usize::from(hit);
        hit
    }

    fn ws(&mut self) {
        while matches!(
            self.s.as_bytes().get(self.i),
            Some(b' ' | b'\t' | b'\n' | b'\r')
        ) {
            self.i += 1;
        }
    }

    fn digits(&mut self) -> usize {
        let n = self.s.as_bytes()[self.i..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        self.i += n;
        n
    }

    fn value(&mut self) -> Option<JVal> {
        self.ws();
        let c = *self.s.as_bytes().get(self.i)?;
        match c {
            b'{' | b'[' => {
                let (obj, close) = (c == b'{', if c == b'{' { b'}' } else { b']' });
                self.i += 1;
                let mut fields: Vec<(Units, JVal)> = Vec::new();
                self.ws();
                if !self.eat(close) {
                    loop {
                        let key = if obj { Some(self.string()?) } else { None };
                        if obj {
                            self.ws();
                            self.eat(b':').then_some(())?;
                        }
                        let v = self.value()?;
                        // A repeated key keeps its first place and takes the last value.
                        if let Some(key) = key {
                            match fields.iter_mut().find(|(k, _)| *k == key) {
                                Some(slot) => slot.1 = v,
                                None => fields.push((key, v)),
                            }
                        }
                        self.ws();
                        if self.eat(close) {
                            break;
                        }
                        self.eat(b',').then_some(())?;
                    }
                }
                Some(if obj { JVal::Obj(fields) } else { JVal::Other })
            }
            b'"' => self.string().map(JVal::Str),
            b't' | b'f' | b'n' => ["true", "false", "null"].iter().find_map(|w| {
                self.s[self.i..]
                    .starts_with(w)
                    .then(|| self.i += w.len())
                    .map(|()| JVal::Other)
            }),
            b'-' | b'0'..=b'9' => {
                self.eat(b'-');
                let int_ok = self.eat(b'0') || self.digits() > 0;
                let frac_ok = !self.eat(b'.') || self.digits() > 0;
                let exp_ok = !(self.eat(b'e') || self.eat(b'E')) || {
                    let _sign = self.eat(b'+') || self.eat(b'-');
                    self.digits() > 0
                };
                (int_ok && frac_ok && exp_ok).then_some(JVal::Other)
            }
            _ => None,
        }
    }

    /// A whole string, quotes included.
    fn string(&mut self) -> Option<Units> {
        self.ws();
        self.eat(b'"').then_some(())?;
        let s = self.string_body()?;
        self.eat(b'"').then_some(s)
    }

    /// The units of a string up to (not including) its closing quote or the end of the input,
    /// escapes decoded; the caller checks for the closing quote.
    fn string_body(&mut self) -> Option<Units> {
        let mut out = Units::new();
        while let Some(c) = self.s[self.i..].chars().next() {
            match c {
                '"' => break,
                '\0'..='\u{1F}' => return None,
                '\\' => {
                    let e = *self.s.as_bytes().get(self.i + 1)?;
                    self.i += 2;
                    let unit = match e {
                        b'"' | b'\\' | b'/' => u16::from(e),
                        b'b' => 0x08,
                        b'f' => 0x0C,
                        b'n' => 0x0A,
                        b'r' => 0x0D,
                        b't' => 0x09,
                        b'u' => {
                            let hex = self.s.get(self.i..self.i + 4)?;
                            hex.bytes().all(|b| b.is_ascii_hexdigit()).then_some(())?;
                            self.i += 4;
                            u16::from_str_radix(hex, 16).ok()?
                        }
                        _ => return None,
                    };
                    out.push(unit);
                }
                _ => {
                    out.extend(c.encode_utf16(&mut [0; 2]).iter());
                    self.i += c.len_utf8();
                }
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(chunks: &[&str]) -> String {
        live_message_of(chunks.iter().map(|s| (*s).to_owned()).collect()).unwrap_or_default()
    }

    fn past(chunks: &[&str]) -> Value {
        answer_written_past_message(chunks.iter().map(|s| (*s).to_owned()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn complete_and_partial_messages() {
        assert_eq!(
            live(&[r#"{"outcome":{"message":"Hi.","questions":[]}}"#]),
            "Hi."
        );
        assert_eq!(live(&[r#"{"outcome":{"mess"#, r#"age":"Trac"#]), "Trac");
        assert_eq!(live(&[r#"{"outcome":{"message":"Half \u00"#]), "Half ");
        assert_eq!(live(&[r#"{"outcome":{"questions":[]}}"#]), "");
        assert_eq!(live(&["plain", "text"]), "plain\n\ntext");
        assert_eq!(live(&["```JSON\n{\"message\":\"F.\"}\n```"]), "F.");
        assert_eq!(live(&[r#"{"outcome":{"message":"a😀\n"#]), "a😀\n");
        assert_eq!(live(&[r#"{"message":"x","n":1e400,"d":[01]}"#]), "x");
        assert_eq!(live(&[r#"{"message":"x","n":-1.5e+3}"#]), "x");
    }

    #[test]
    fn written_past_message() {
        assert_eq!(
            past(&[r#"{"outcome":{"message":"Done.","#, r#""x":"y"#]),
            Value::from(36)
        );
        assert_eq!(past(&[r#"{"outcome":{"message":"Do"#]), Value::Null);
        assert_eq!(past(&[r#"{"message":"Done."}"#]), Value::Null);
        assert_eq!(past(&["not json"]), Value::Null);
    }
}
