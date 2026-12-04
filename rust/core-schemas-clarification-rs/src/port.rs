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

/// Port of `unwrapOutcome` (`packages/core/src/schemas/clarification.ts:90`): the `outcome`,
/// only when it is the whole of the object.
pub fn unwrap_outcome(raw: Value) -> Result<Value, String> {
    let one = object(&raw).filter(|o| o.len() == 1);
    let whole = one.and_then(|o| o.get("outcome"));
    Ok(whole.map_or_else(|| raw.clone(), Value::clone))
}

/// The object, when JS would call the value one (`typeof` "object", not null, not an array).
fn object(value: &Value) -> Option<&Map<String, Value>> {
    matches!(Js::of(value).kind(), Kind::Object(_)).then(|| value.as_object())?
}

/// Port of `parseIfFenced` (`packages/core/src/schemas/clarification.ts:120`).
pub fn parse_if_fenced(raw: Value) -> Result<Value, String> {
    let units = crate::js::string_units(&raw);
    Ok(units.and_then(|units| fenced(&units)).unwrap_or(raw))
}

/// `trim()`, or `trimStart()` without `end`, on code units.
fn trim(units: &[u16], end: bool) -> &[u16] {
    let ws = |u: &&u16| char::from_u32(u32::from(**u)).is_some_and(is_js_whitespace);
    let units = &units[units.iter().take_while(ws).count()..];
    &units[..units.len() - units.iter().rev().take_while(ws).count() * usize::from(end)]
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
    (text.first() == Some(&u16::from(b'{'))).then_some(())?;
    let mut p = Parser(text, 0);
    let v = p.value()?;
    (p.peek(true) == 0 && p.1 == text.len()).then_some(v)
}

const DIGITS: [u16; 10] = [48, 49, 50, 51, 52, 53, 54, 55, 56, 57];

/// `JSON.parse`, over code units and a cursor; `None` where it throws.
struct Parser<'s>(&'s [u16], usize);

impl Parser<'_> {
    /// Moves past every unit in `set`: whether there was one.
    fn skip(&mut self, set: &[u16]) -> bool {
        let rest = &self.0[self.1..];
        let n = rest.iter().take_while(|u| set.contains(u)).count();
        self.1 += n;
        n > 0
    }

    /// The unit at the cursor, after whitespace when `ws`; `0` past the end, where a NUL
    /// would be refused anyway.
    fn peek(&mut self, ws: bool) -> u16 {
        let _ = ws && self.skip(&[9, 10, 13, 32]);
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
            let unit = self.peek(false);
            self.1 += 1;
            match unit {
                0x22 => return Some(out),
                0..=0x1F => return None,
                0x5C => out.push(self.escape()?),
                _ => out.push(unit),
            }
        }
    }

    /// The unit an escape after `\` stands for.
    fn escape(&mut self) -> Option<u16> {
        let e = u8::try_from(self.peek(false)).ok()?;
        self.1 += 1;
        if let Some(k) = b"\"\\/bfnrt".iter().position(|b| *b == e) {
            return Some([34, 92, 47, 8, 12, 10, 13, 9][k]);
        }
        let hex = String::from_utf16(self.0.get(self.1..self.1 + 4)?).ok()?;
        self.1 += 4;
        (e == b'u' && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
        u16::from_str_radix(&hex, 16).ok()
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
    let string = |v: &Js<'_>, min| matches!(v.kind(), Kind::String(u) if u.len() >= min);
    let text = |k| string(&field(k), 1).then(|| field(k).to_value());
    let strings = |a: &[Value]| a.iter().all(|s| string(&Js::of(s), 0));
    let (opts, free) = (field("options"), field("allow_free_text"));
    (opts.is_undefined() || matches!(opts.kind(), Kind::Array(a) if strings(a))).then_some(())?;
    (free.is_undefined() || matches!(free.kind(), Kind::Bool(_))).then_some(())?;
    let (id, q, why) = (text("id")?, text("question")?, text("why")?);
    let opts = opts.json().cloned().unwrap_or_else(|| json!([]));
    let free = free.json().cloned().unwrap_or(Value::Bool(true));
    Some(json!({ "id": id, "question": q, "why": why, "options": opts, "allow_free_text": free }))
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
        let text = "```JSON\n{\"b\":1,\"2\":[null,-0,1e400],\"1\":\"\\ud800\",\"b\":{}}```";
        let w = r#"{"1":{"$utf16":[55296]},"2":[null,{"$num":"-0"},{"$num":"Infinity"}],"b":{}}"#;
        let got = parse_if_fenced(json!(text)).map(|v| v.to_string());
        assert_eq!(got, Ok(w.into()));
        let q = r#"{"outcome":{"status":"clarification_required","questions":[{"id":"a","question":"q","why":"w","x":1}]}}"#;
        let out = r#"{"id":"a","question":"q","why":"w","options":[],"allow_free_text":true}"#;
        let got = as_clarification(json!(q)).ok().flatten();
        assert_eq!(got.map(|c| c["questions"][0].to_string()), Some(out.into()));
    }
}
