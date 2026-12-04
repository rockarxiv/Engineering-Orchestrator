//! The Rust port of `packages/core/src/outcome-shape.ts`: the words inside an `outcome`
//! envelope, with `parseIfFenced` and `unwrapOutcome` from `@eo/core` ported beside it.
//!
//! `trim` and the regex's `\s` strip JS whitespace (`eo_js::is_js_whitespace`); the fence's
//! `/i` without `u` folds ASCII only. `JSON.parse` is the small JS-compatible parser from
//! `rust/core-live-output-rs` (copied): it takes `1e400`, lone `\ud800` escapes and any depth,
//! and keeps strings as UTF-16 code units, since only the shape of the parsed value is read.

#![forbid(unsafe_code)]

use eo_js::is_js_whitespace;
use serde_json::Value;

type Units = Vec<u16>;

/// The fields an outcome puts words in, in the order a reader wants them.
const PROSE_FIELDS: [&str; 4] = ["summary", "message", "feedback", "handoff"];

/// Port of `parseIfFenced` (`packages/core/src/schemas/clarification.ts:120`), for a string:
/// the parsed object, or `None` when the original returns its input untouched.
fn parse_if_fenced(raw: &str) -> Option<JVal> {
    let mut unfenced = raw.trim_matches(is_js_whitespace);
    // .replace(/^```(?:json)?\s*/i, "")
    if let Some(rest) = unfenced.strip_prefix("```") {
        let json = matches!(rest.get(..4), Some(tag) if tag.eq_ignore_ascii_case("json"));
        unfenced = rest[if json { 4 } else { 0 }..].trim_start_matches(is_js_whitespace);
    }
    // .replace(/```$/, "").trim()
    let unfenced = unfenced
        .strip_suffix("```")
        .unwrap_or(unfenced)
        .trim_matches(is_js_whitespace);
    if !unfenced.starts_with('{') {
        return None;
    }
    json_parse(unfenced)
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

/// Port of `outcomeProse` (`packages/core/src/outcome-shape.ts:38`).
pub fn outcome_prose(text: String) -> Result<Value, String> {
    Ok(prose_of(&text).map_or(Value::Null, |units| crate::js::utf16_string(&units)))
}

fn prose_of(text: &str) -> Option<Units> {
    // A string that is not fenced JSON comes back untouched, and so does an object that is not
    // only an `outcome` (`unwrapOutcome`): the same value back means this was never an outcome.
    let JVal::Obj(mut parsed) = parse_if_fenced(text)? else {
        return None;
    };
    let outcome: Units = "outcome".encode_utf16().collect();
    let record = match (parsed.pop(), parsed.is_empty()) {
        (Some((key, JVal::Obj(record))), true) if key == outcome => record,
        _ => return None,
    };
    let mut said: Vec<Units> = Vec::new();
    for key in PROSE_FIELDS {
        let key: Units = key.encode_utf16().collect();
        // The first entry is the one: the parser keeps a repeated key in one place.
        if let Some((_, JVal::Str(value))) = record.iter().find(|(k, _)| *k == key)
            && !char::decode_utf16(value.iter().copied()).all(|c| c.is_ok_and(is_js_whitespace))
            && !said.contains(value)
        {
            said.push(value.clone());
        }
    }
    (!said.is_empty()).then(|| said.join(&[0x0A, 0x0A][..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prose, or `-` for `null`.
    fn p(s: &str) -> String {
        prose_of(s).map_or("-".into(), |u| String::from_utf16_lossy(&u))
    }

    #[test]
    fn envelopes_only() {
        assert_eq!(p(r#"{"outcome":{"summary":"A","handoff":"A"}}"#), "A");
        assert_eq!(
            p("```JSON\n{\"outcome\":{\"message\":\"m\",\"summary\":\"s\"}}\n```"),
            "s\n\nm"
        );
        assert_eq!(p(r#"{"outcome":{"summary":"x","n":1e400}}"#), "x");
        assert_eq!(p(r#"{"summary":"x"}"#), "-");
        assert_eq!(p(r#"{"outcome":{"summary":"x"},"b":1}"#), "-");
        assert_eq!(p(r#"{"outcome":["x"]}"#), "-");
        assert_eq!(p("{\"outcome\":{\"summary\":\" \u{3000}\"}}"), "-");
        assert_eq!(p("not json"), "-");
        assert_eq!(p(r#"{"outcome":{"summary":"a","summary":"b"}}"#), "b");
        let deep = "[".repeat(300) + &"]".repeat(300);
        assert_eq!(
            p(&format!(r#"{{"outcome":{{"summary":"d","x":{deep}}}}}"#)),
            "d"
        );
        let lone = r#"{"outcome":{"summary":"\ud800"}}"#;
        assert_eq!(
            outcome_prose(lone.into()),
            Ok(crate::js::utf16_string(&[0xD800]))
        );
        assert_eq!(p(r#"{"outcome":{"summary":"x"}} trailing"#), "-");
    }
}
