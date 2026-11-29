//! The Rust port of `packages/core/src/schemas/clarification.ts`: an agent saying it cannot
//! proceed, and what it needs (KAN-29).
//!
//! `unwrapOutcome` and `parseIfFenced` follow `rust/core-outcome-shape-rs` (copied): `trim` and
//! the fence regex's `\s` strip JS whitespace, the fence's `/i` without `u` folds ASCII only, and
//! `JSON.parse` is its small JS-compatible parser, widened here to build the whole value: numbers
//! as JS reads them (`1e400` is `Infinity`, `-0` stays `-0`), strings as UTF-16 code units (a
//! lone `\ud800` survives), any depth, a repeated key in its first place with its last value,
//! and array-index keys first, ascending. `ClarificationRequiredSchema.safeParse` is checked as
//! zod 4 (`zod@4.6.7`) checks it: plain objects only, the shape's keys in order, defaults where
//! a key is `undefined`, unknown keys stripped.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_value};
use serde_json::{Map, Value, json};

/// Port of `unwrapOutcome` (`packages/core/src/schemas/clarification.ts:90`).
pub fn unwrap_outcome(raw: Value) -> Result<Value, String> {
    // Only when `outcome` is the whole of it.
    Ok(match object(&raw) {
        Some(o) if o.len() == 1 && o.contains_key("outcome") => {
            Js::opt(o.get("outcome")).to_value()
        }
        _ => raw,
    })
}

/// The object, when JS would call the value one (`typeof` "object", not null, not an array).
fn object(value: &Value) -> Option<&Map<String, Value>> {
    matches!(Js::of(value).kind(), Kind::Object(_)).then(|| value.as_object())?
}

/// Port of `parseIfFenced` (`packages/core/src/schemas/clarification.ts:120`).
pub fn parse_if_fenced(raw: Value) -> Result<Value, String> {
    let Kind::String(units) = Js::of(&raw).kind() else {
        return Ok(raw);
    };
    Ok(fenced(&units).unwrap_or(raw))
}

fn is_ws(u: &&u16) -> bool {
    char::from_u32(u32::from(**u)).is_some_and(is_js_whitespace)
}

/// `trim()`, or `trimStart()` without `end`, on code units.
fn trim(units: &[u16], end: bool) -> &[u16] {
    let units = &units[units.iter().take_while(is_ws).count()..];
    &units[..units.len()
        - if end {
            units.iter().rev().take_while(is_ws).count()
        } else {
            0
        }]
}

/// The parsed value, or `None` where the original returns its input untouched.
fn fenced(raw: &[u16]) -> Option<Value> {
    let mut text = trim(raw, true);
    // .replace(/^```(?:json)?\s*/i, "")
    if let Some(rest) = text.strip_prefix(&[96; 3][..]) {
        let tag = rest.get(..4).map(String::from_utf16_lossy);
        let json = tag.is_some_and(|tag| tag.eq_ignore_ascii_case("json"));
        text = trim(&rest[if json { 4 } else { 0 }..], false);
    }
    // .replace(/```$/, "").trim()
    let text = trim(text.strip_suffix(&[96; 3][..]).unwrap_or(text), true);
    if text.first() != Some(&u16::from(b'{')) {
        return None;
    }
    let mut p = Parser(text, 0);
    let v = p.value()?;
    (p.peek(true) == 0 && p.1 == text.len()).then_some(v)
}

const WS: [u16; 4] = [9, 10, 13, 32];
const DIGITS: [u16; 10] = [48, 49, 50, 51, 52, 53, 54, 55, 56, 57];

/// `JSON.parse`, over code units and a cursor; `None` where it throws.
struct Parser<'s>(&'s [u16], usize);

impl Parser<'_> {
    /// Moves past every unit in `set`: whether there was one.
    fn skip(&mut self, set: &[u16]) -> bool {
        let start = self.1;
        while self.0.get(self.1).is_some_and(|u| set.contains(u)) {
            self.1 += 1;
        }
        self.1 > start
    }

    /// The unit at the cursor, after whitespace when `ws`; `0` past the end, where a NUL
    /// would be refused anyway.
    fn peek(&mut self, ws: bool) -> u16 {
        let _ = ws && self.skip(&WS);
        self.0.get(self.1).copied().unwrap_or(0)
    }

    fn eat(&mut self, c: u8, ws: bool) -> bool {
        let hit = self.peek(ws) == u16::from(c);
        self.1 += usize::from(hit);
        hit
    }

    fn value(&mut self) -> Option<Value> {
        let (c, start) = (u8::try_from(self.peek(true)).ok()?, self.1);
        Some(match c {
            b'{' | b'[' => {
                let (mut fields, mut items) = (Map::new(), Vec::new());
                self.1 += 1;
                while !self.eat(c + 2, true) {
                    let first = fields.is_empty() && items.is_empty();
                    (first || self.eat(b',', true)).then_some(())?;
                    if c == b'[' {
                        items.push(self.value()?);
                        continue;
                    }
                    let key = String::from_utf16_lossy(&self.string()?);
                    self.eat(b':', true).then_some(())?;
                    fields.insert(key, self.value()?);
                }
                if c == b'[' {
                    return Some(Value::Array(items));
                }
                let mut entries: Vec<_> = fields.into_iter().collect();
                entries.sort_by_key(|(k, _)| array_index(k).map_or((1, 0), |n| (0, n)));
                Value::Object(entries.into_iter().collect())
            }
            b'"' => crate::js::utf16_string(&self.string()?),
            b'-' | b'0'..=b'9' => {
                self.eat(b'-', false);
                (self.eat(b'0', false) || self.skip(&DIGITS)).then_some(())?;
                (!self.eat(b'.', false) || self.skip(&DIGITS)).then_some(())?;
                if self.eat(b'e', false) || self.eat(b'E', false) {
                    let _sign = self.eat(b'+', false) || self.eat(b'-', false);
                    self.skip(&DIGITS).then_some(())?;
                }
                // ASCII digits, signs, `.` and `e`, which Rust reads to the same double as JS.
                let text = String::from_utf16_lossy(&self.0[start..self.1]);
                number_value(text.parse().ok()?)
            }
            _ => {
                let at = |w: &&&str| self.0[start..].starts_with(&crate::utf16::units(w));
                let word = ["true", "false", "null"].iter().find(at)?;
                self.1 += word.len();
                serde_json::from_str(word).ok()?
            }
        })
    }

    /// A whole string, quotes included, as code units with escapes decoded.
    fn string(&mut self) -> Option<Vec<u16>> {
        let mut out = Vec::new();
        self.eat(b'"', true).then_some(())?;
        loop {
            let (unit, at) = (self.peek(false), self.1 + 1);
            self.1 += 1;
            match unit {
                0x22 => return Some(out),
                0..=0x1F => return None,
                0x5C => {
                    self.1 += 1;
                    let e = u8::try_from(*self.0.get(at)?).ok()?;
                    if let Some(k) = b"\"\\/bfnrt".iter().position(|b| *b == e) {
                        out.push([34, 92, 47, 8, 12, 10, 13, 9][k]);
                        continue;
                    }
                    let hex = String::from_utf16(self.0.get(at + 1..at + 5)?).ok()?;
                    (e == b'u' && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
                    out.push(u16::from_str_radix(&hex, 16).ok()?);
                    self.1 += 4;
                }
                _ => out.push(unit),
            }
        }
    }
}

/// A key JS orders before the others: an array index. (From `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `ClarificationQuestionSchema.safeParse(value)`: the data, or `None` where it fails.
fn question(value: &Value) -> Option<Value> {
    let o = object(value)?;
    let field = |key| Js::opt(o.get(key));
    let text = |key| matches!(field(key).kind(), Kind::String(u) if !u.is_empty());
    let strings = |a: &[Value]| {
        a.iter()
            .all(|s| matches!(Js::of(s).kind(), Kind::String(_)))
    };
    let options = match field("options").kind() {
        Kind::Undefined => json!([]),
        Kind::Array(a) if strings(a) => Value::Array(a.to_vec()),
        _ => return None,
    };
    let free = match field("allow_free_text").kind() {
        Kind::Undefined => true,
        Kind::Bool(b) => b,
        _ => return None,
    };
    (text("id") && text("question") && text("why")).then_some(())?;
    let [id, question, why] = ["id", "question", "why"].map(|key| field(key).to_value());
    Some(
        json!({ "id": id, "question": question, "why": why, "options": options, "allow_free_text": free }),
    )
}

/// Port of `asClarification` (`packages/core/src/schemas/clarification.ts:145`):
/// `ClarificationRequiredSchema.safeParse`, the data or `null`.
pub fn as_clarification(raw: Value) -> Result<Option<Value>, String> {
    let candidate = unwrap_outcome(parse_if_fenced(raw)?)?;
    let field = |key| object(&candidate).and_then(|o| o.get(key));
    let status = Js::opt(field("status"));
    let questions = field("questions").and_then(Value::as_array);
    let questions: Option<Vec<_>> = questions.and_then(|q| q.iter().map(question).collect());
    let questions = questions.filter(|q| !q.is_empty() && status.is_str("clarification_required"));
    Ok(questions.map(|questions| json!({ "status": status.to_value(), "questions": questions })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_js_and_checks_like_zod() {
        let q =
            r#"{"status":"clarification_required","questions":[{"id":"a","question":"q","why":"w""#;
        let cases = [
            ("```JSON\n{\"a\":1}\n```", r#"{"a":1}"#),
            (
                r#"{"b":1,"2":[true,null,-5e-1],"1":"\u0041","b":{}}"#,
                r#"{"1":"A","2":[true,null,-0.5],"b":{}}"#,
            ),
            (
                r#"{"n":1e400,"z":-0,"s":"\ud800"}"#,
                r#"{"n":{"$num":"Infinity"},"z":{"$num":"-0"},"s":{"$utf16":[55296]}}"#,
            ),
            ("```js {\"a\":1}", r#""```js {\"a\":1}""#),
            ("{\"n\":01} {\"a\":tru}", r#""{\"n\":01} {\"a\":tru}""#),
            (
                &format!("{q},\"x\":1}}]}}"),
                &format!("{q},\"options\":[],\"allow_free_text\":true}}]}}"),
            ),
        ];
        for (text, want) in cases {
            let parsed = parse_if_fenced(json!(text)).unwrap_or_default();
            let want: Value = serde_json::from_str(want).unwrap_or_default();
            let clarified = as_clarification(json!(text)).unwrap_or_default();
            assert_eq!(
                (parsed.clone(), clarified.is_some()),
                (want.clone(), text.contains("status"))
            );
            assert!(clarified.is_none_or(|c| c == want));
        }
        let ask = |q: Value| {
            as_clarification(json!({ "status": "clarification_required", "questions": q }))
        };
        assert_eq!(ask(json!([])), Ok(None));
        assert_eq!(
            ask(json!([{ "id": "", "question": "q", "why": "w" }])),
            Ok(None)
        );
        assert_eq!(
            ask(json!([{ "id": "a", "question": "q", "why": "w", "options": [1] }])),
            Ok(None)
        );
    }
}
