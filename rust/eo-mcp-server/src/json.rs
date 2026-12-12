//! JSON as `JSON.parse` reads it and `JSON.stringify` writes it.
//!
//! Three things a general-purpose JSON crate does differently, each of which would change a byte
//! this service writes: an object's own keys come back with the array-index keys first, ascending,
//! and the rest in the order they were first written (`{"b":1,"2":2}` round-trips as
//! `{"2":2,"b":1}`); a number is a double, written the way `Number.prototype.toString` writes it
//! (`1e+21`, `0` for `-0`, `null` for what does not fit); and a string may hold a lone surrogate,
//! written as a lowercase `\udXXX` escape.

use crate::jsstr::JsStr;

/// The deepest `JSON.stringify` goes before V8 runs out of stack, as measured on Node 22.
const STRINGIFY_DEPTH_LIMIT: usize = 4165;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(JsStr),
    Arr(Vec<Json>),
    Obj(Obj),
}

/// An ordinary object's own properties, in the order JavaScript enumerates them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Obj {
    entries: Vec<(JsStr, Json)>,
}

/// What JavaScript would have thrown. Its message is what a `catch` reading `error.message` sees.
#[derive(Debug, Clone, PartialEq)]
pub struct Thrown(pub String);

/// The integer an array-index key names, or None for any other key.
fn array_index(key: &JsStr) -> Option<u32> {
    let units = key.units();
    if units.is_empty()
        || units.len() > 10
        || !units.iter().all(|unit| (0x30..=0x39).contains(unit))
    {
        return None;
    }
    if units.len() > 1 && units[0] == 0x30 {
        return None;
    }
    let value = units
        .iter()
        .fold(0u64, |value, unit| value * 10 + u64::from(*unit - 0x30));
    if value < 4_294_967_295 {
        u32::try_from(value).ok()
    } else {
        None
    }
}

impl Obj {
    pub fn new() -> Self {
        Obj {
            entries: Vec::new(),
        }
    }

    /// `object[key] = value`: an existing key keeps its place; a new one takes JavaScript's.
    pub fn set(&mut self, key: JsStr, value: Json) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            entry.1 = value;
            return;
        }
        match array_index(&key) {
            Some(index) => {
                let at = self
                    .entries
                    .iter()
                    .position(|(existing, _)| {
                        array_index(existing).is_none_or(|other| other > index)
                    })
                    .unwrap_or(self.entries.len());
                self.entries.insert(at, (key, value));
            }
            None => self.entries.push((key, value)),
        }
    }

    pub fn insert(&mut self, key: &str, value: Json) {
        self.set(JsStr::from(key), value);
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.entries
            .iter()
            .find(|(existing, _)| existing.eq_str(key))
            .map(|(_, value)| value)
    }

    pub fn keys(&self) -> impl Iterator<Item = &JsStr> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn entries(&self) -> &[(JsStr, Json)] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `hasOnlyKeys(value, allowed)`.
    pub fn has_only_keys(&self, allowed: &[&str]) -> bool {
        self.keys()
            .all(|key| allowed.iter().any(|name| key.eq_str(name)))
    }
}

/// Builds an object literal: `obj![("a", value), ("b", value)]`.
#[macro_export]
macro_rules! obj {
    ($(($key:expr, $value:expr)),* $(,)?) => {{
        let mut object = $crate::json::Obj::new();
        $(object.insert($key, $value);)*
        $crate::json::Json::Obj(object)
    }};
}

impl Json {
    pub fn str(text: &str) -> Json {
        Json::Str(JsStr::from(text))
    }

    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Json::Obj(object) => Some(object),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&JsStr> {
        match self {
            Json::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_str(&self, text: &str) -> bool {
        matches!(self, Json::Str(value) if value.eq_str(text))
    }

    /// `value?.[key]` on a JSON value: only an object has own properties of these names.
    pub fn prop(&self, key: &str) -> Option<&Json> {
        self.as_obj().and_then(|object| object.get(key))
    }
}

/// Dropping a deeply nested value without recursing into it.
impl Drop for Json {
    fn drop(&mut self) {
        let mut pending: Vec<Json> = Vec::new();
        match self {
            Json::Arr(items) if !items.is_empty() => pending.append(items),
            Json::Obj(object) if !object.entries.is_empty() => {
                pending.extend(object.entries.drain(..).map(|(_, value)| value))
            }
            _ => return,
        }
        while let Some(mut value) = pending.pop() {
            match &mut value {
                Json::Arr(items) => pending.append(items),
                Json::Obj(object) => {
                    pending.extend(object.entries.drain(..).map(|(_, value)| value))
                }
                _ => {}
            }
        }
    }
}

// ── JSON.parse ────────────────────────────────────────────────

struct Parser<'a> {
    text: &'a [u16],
    at: usize,
}

enum Frame {
    Arr(Vec<Json>),
    Obj(Obj, JsStr),
}

fn syntax_error() -> Thrown {
    Thrown("Unexpected token in JSON".to_string())
}

impl Parser<'_> {
    fn peek(&self) -> Option<u16> {
        self.text.get(self.at).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(0x20 | 0x09 | 0x0A | 0x0D)) {
            self.at += 1;
        }
    }

    fn expect(&mut self, unit: u16) -> Result<(), Thrown> {
        if self.peek() == Some(unit) {
            self.at += 1;
            Ok(())
        } else {
            Err(syntax_error())
        }
    }

    fn literal(&mut self, word: &str) -> Result<(), Thrown> {
        for unit in word.encode_utf16() {
            self.expect(unit)?;
        }
        Ok(())
    }

    fn string(&mut self) -> Result<JsStr, Thrown> {
        self.expect(0x22)?;
        let mut out = Vec::new();
        loop {
            let unit = self.peek().ok_or_else(syntax_error)?;
            self.at += 1;
            match unit {
                0x22 => return Ok(JsStr(out)),
                0x5C => {
                    let escape = self.peek().ok_or_else(syntax_error)?;
                    self.at += 1;
                    match escape {
                        0x22 => out.push(0x22),
                        0x5C => out.push(0x5C),
                        0x2F => out.push(0x2F),
                        0x62 => out.push(0x08),
                        0x66 => out.push(0x0C),
                        0x6E => out.push(0x0A),
                        0x72 => out.push(0x0D),
                        0x74 => out.push(0x09),
                        0x75 => {
                            let mut value = 0u16;
                            for _ in 0..4 {
                                let digit = self
                                    .peek()
                                    .and_then(|unit| char::from_u32(u32::from(unit)))
                                    .and_then(|ch| ch.to_digit(16))
                                    .ok_or_else(syntax_error)?;
                                self.at += 1;
                                value = value * 16
                                    + u16::try_from(digit).map_err(|_| syntax_error())?;
                            }
                            out.push(value);
                        }
                        _ => return Err(syntax_error()),
                    }
                }
                0x00..=0x1F => return Err(syntax_error()),
                other => out.push(other),
            }
        }
    }

    fn number(&mut self) -> Result<f64, Thrown> {
        let start = self.at;
        if self.peek() == Some(0x2D) {
            self.at += 1;
        }
        match self.peek() {
            Some(0x30) => self.at += 1,
            Some(0x31..=0x39) => {
                while matches!(self.peek(), Some(0x30..=0x39)) {
                    self.at += 1;
                }
            }
            _ => return Err(syntax_error()),
        }
        if self.peek() == Some(0x2E) {
            self.at += 1;
            if !matches!(self.peek(), Some(0x30..=0x39)) {
                return Err(syntax_error());
            }
            while matches!(self.peek(), Some(0x30..=0x39)) {
                self.at += 1;
            }
        }
        if matches!(self.peek(), Some(0x65 | 0x45)) {
            self.at += 1;
            if matches!(self.peek(), Some(0x2B | 0x2D)) {
                self.at += 1;
            }
            if !matches!(self.peek(), Some(0x30..=0x39)) {
                return Err(syntax_error());
            }
            while matches!(self.peek(), Some(0x30..=0x39)) {
                self.at += 1;
            }
        }
        let literal = String::from_utf16_lossy(&self.text[start..self.at]);
        literal.parse::<f64>().map_err(|_| syntax_error())
    }

    /// A scalar, or the opening of a container (pushed onto `stack`).
    fn value_start(&mut self, stack: &mut Vec<Frame>) -> Result<Option<Json>, Thrown> {
        self.skip_whitespace();
        match self.peek() {
            Some(0x7B) => {
                self.at += 1;
                self.skip_whitespace();
                if self.peek() == Some(0x7D) {
                    self.at += 1;
                    return Ok(Some(Json::Obj(Obj::new())));
                }
                let key = self.string()?;
                self.skip_whitespace();
                self.expect(0x3A)?;
                stack.push(Frame::Obj(Obj::new(), key));
                Ok(None)
            }
            Some(0x5B) => {
                self.at += 1;
                self.skip_whitespace();
                if self.peek() == Some(0x5D) {
                    self.at += 1;
                    return Ok(Some(Json::Arr(Vec::new())));
                }
                stack.push(Frame::Arr(Vec::new()));
                Ok(None)
            }
            Some(0x22) => Ok(Some(Json::Str(self.string()?))),
            Some(0x74) => self.literal("true").map(|()| Some(Json::Bool(true))),
            Some(0x66) => self.literal("false").map(|()| Some(Json::Bool(false))),
            Some(0x6E) => self.literal("null").map(|()| Some(Json::Null)),
            Some(0x2D | 0x30..=0x39) => Ok(Some(Json::Num(self.number()?))),
            _ => Err(syntax_error()),
        }
    }
}

/// `JSON.parse(text)`, without recursion, so nesting is bounded only by memory as V8's is.
pub fn parse(text: &JsStr) -> Result<Json, Thrown> {
    let mut parser = Parser {
        text: text.units(),
        at: 0,
    };
    let mut stack: Vec<Frame> = Vec::new();
    let mut done: Option<Json> = parser.value_start(&mut stack)?;
    loop {
        let Some(value) = done.take() else {
            done = parser.value_start(&mut stack)?;
            continue;
        };
        let Some(frame) = stack.last_mut() else {
            parser.skip_whitespace();
            return if parser.at == parser.text.len() {
                Ok(value)
            } else {
                Err(syntax_error())
            };
        };
        parser.skip_whitespace();
        match frame {
            Frame::Arr(items) => {
                items.push(value);
                match parser.peek() {
                    Some(0x2C) => parser.at += 1,
                    Some(0x5D) => {
                        parser.at += 1;
                        if let Some(Frame::Arr(items)) = stack.pop() {
                            done = Some(Json::Arr(items));
                        }
                    }
                    _ => return Err(syntax_error()),
                }
            }
            Frame::Obj(object, key) => {
                object.set(std::mem::take(key), value);
                match parser.peek() {
                    Some(0x2C) => {
                        parser.at += 1;
                        parser.skip_whitespace();
                        let next = parser.string()?;
                        parser.skip_whitespace();
                        parser.expect(0x3A)?;
                        *key = next;
                    }
                    Some(0x7D) => {
                        parser.at += 1;
                        if let Some(Frame::Obj(object, _)) = stack.pop() {
                            done = Some(Json::Obj(object));
                        }
                    }
                    _ => return Err(syntax_error()),
                }
            }
        }
    }
}

// ── JSON.stringify ────────────────────────────────────────────

/// `Number.prototype.toString()` for a finite double.
pub fn number_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    // `{:e}` is the shortest representation that reads back as the same double: its digits are
    // the `s` and `k` of the specification's algorithm, and its exponent is `n - 1`.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let k = i64::try_from(digits.len()).unwrap_or(1);
    let n = exponent + 1;
    let body = if k <= n && n <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(n - k).unwrap_or(0))
        )
    } else if 0 < n && n <= 21 {
        let split = usize::try_from(n).unwrap_or(0);
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(usize::try_from(-n).unwrap_or(0)))
    } else {
        let e = n - 1;
        let exp = if e >= 0 {
            format!("+{e}")
        } else {
            format!("-{}", -e)
        };
        if k == 1 {
            format!("{digits}e{exp}")
        } else {
            format!("{}.{}e{exp}", &digits[..1], &digits[1..])
        }
    };
    format!("{sign}{body}")
}

fn quote_into(text: &JsStr, out: &mut Vec<u16>) {
    out.push(0x22);
    let units = text.units();
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        match unit {
            0x22 => out.extend_from_slice(&[0x5C, 0x22]),
            0x5C => out.extend_from_slice(&[0x5C, 0x5C]),
            0x08 => out.extend_from_slice(&[0x5C, 0x62]),
            0x0C => out.extend_from_slice(&[0x5C, 0x66]),
            0x0A => out.extend_from_slice(&[0x5C, 0x6E]),
            0x0D => out.extend_from_slice(&[0x5C, 0x72]),
            0x09 => out.extend_from_slice(&[0x5C, 0x74]),
            0x00..=0x1F => out.extend(format!("\\u{unit:04x}").encode_utf16()),
            0xD800..=0xDBFF
                if units
                    .get(index + 1)
                    .is_some_and(|next| (0xDC00..=0xDFFF).contains(next)) =>
            {
                out.push(unit);
                out.push(units[index + 1]);
                index += 1;
            }
            0xD800..=0xDFFF => out.extend(format!("\\u{unit:04x}").encode_utf16()),
            _ => out.push(unit),
        }
        index += 1;
    }
    out.push(0x22);
}

fn write_value(
    value: &Json,
    indent: Option<&str>,
    depth: usize,
    out: &mut Vec<u16>,
) -> Result<(), Thrown> {
    if depth >= STRINGIFY_DEPTH_LIMIT && !is_empty_container(value) {
        return Err(Thrown("Maximum call stack size exceeded".to_string()));
    }
    match value {
        Json::Null => out.extend("null".encode_utf16()),
        Json::Bool(true) => out.extend("true".encode_utf16()),
        Json::Bool(false) => out.extend("false".encode_utf16()),
        Json::Num(number) if number.is_finite() => {
            out.extend(number_to_string(*number).encode_utf16())
        }
        Json::Num(_) => out.extend("null".encode_utf16()),
        Json::Str(text) => quote_into(text, out),
        Json::Arr(items) => {
            if items.is_empty() {
                out.extend("[]".encode_utf16());
                return Ok(());
            }
            out.push(0x5B);
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(0x2C);
                }
                newline(indent, depth + 1, out);
                write_value(item, indent, depth + 1, out)?;
            }
            newline(indent, depth, out);
            out.push(0x5D);
        }
        Json::Obj(object) => {
            if object.is_empty() {
                out.extend("{}".encode_utf16());
                return Ok(());
            }
            out.push(0x7B);
            for (index, (key, item)) in object.entries().iter().enumerate() {
                if index > 0 {
                    out.push(0x2C);
                }
                newline(indent, depth + 1, out);
                quote_into(key, out);
                out.push(0x3A);
                if indent.is_some() {
                    out.push(0x20);
                }
                write_value(item, indent, depth + 1, out)?;
            }
            newline(indent, depth, out);
            out.push(0x7D);
        }
    }
    Ok(())
}

fn is_empty_container(value: &Json) -> bool {
    match value {
        Json::Arr(items) => items.is_empty(),
        Json::Obj(object) => object.is_empty(),
        _ => true,
    }
}

fn newline(indent: Option<&str>, depth: usize, out: &mut Vec<u16>) {
    if let Some(indent) = indent {
        out.push(0x0A);
        for _ in 0..depth {
            out.extend(indent.encode_utf16());
        }
    }
}

/// `JSON.stringify(value)`.
pub fn stringify(value: &Json) -> Result<JsStr, Thrown> {
    let mut out = Vec::new();
    write_value(value, None, 0, &mut out)?;
    Ok(JsStr(out))
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Json) -> Result<JsStr, Thrown> {
    let mut out = Vec::new();
    write_value(value, Some("  "), 0, &mut out)?;
    Ok(JsStr(out))
}

/// A JSON text as the UTF-8 bytes a stream writes: a lone surrogate never reaches here unescaped.
pub fn to_utf8(text: &JsStr) -> Vec<u8> {
    text.to_lossy().into_bytes()
}

// ── ToString ──────────────────────────────────────────────────

/// `` `${value}` `` for a value `JSON.parse` made. An object with its own `toString` property
/// cannot be made a primitive (the property is not callable, and `valueOf` answers the object),
/// which JavaScript throws for.
pub fn to_js_string(value: Option<&Json>) -> Result<JsStr, Thrown> {
    match value {
        None => Ok(JsStr::from("undefined")),
        Some(Json::Null) => Ok(JsStr::from("null")),
        Some(Json::Bool(flag)) => Ok(JsStr::from(if *flag { "true" } else { "false" })),
        Some(Json::Num(number)) => Ok(JsStr::from(number_to_string(*number))),
        Some(Json::Str(text)) => Ok(text.clone()),
        Some(Json::Obj(object)) => {
            if object.get("toString").is_some() {
                Err(Thrown(
                    "Cannot convert object to primitive value".to_string(),
                ))
            } else {
                Ok(JsStr::from("[object Object]"))
            }
        }
        Some(Json::Arr(items)) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(match item {
                    Json::Null => JsStr::new(),
                    other => to_js_string(Some(other))?,
                });
            }
            Ok(JsStr::join(&parts, ","))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(text: &str) -> String {
        match parse(&JsStr::from(text)).and_then(|value| stringify(&value)) {
            Ok(out) => out.to_lossy(),
            Err(error) => format!("error: {}", error.0),
        }
    }

    #[test]
    fn writes_numbers_as_javascript_does() {
        for (value, expected) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.5, "1.5"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012345680000.0, "123456789012345680000"),
            (0.000001, "0.000001"),
            (0.0000001, "1e-7"),
            (1.2345e-7, "1.2345e-7"),
            (-2.5e30, "-2.5e+30"),
            (0.1 + 0.2, "0.30000000000000004"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
        ] {
            assert_eq!(number_to_string(value), expected);
        }
    }

    #[test]
    fn orders_keys_as_an_ordinary_object() {
        assert_eq!(
            round_trip(r#"{"b":1,"2":2,"a":3,"1":4,"01":5,"4294967295":6,"4294967294":7}"#),
            r#"{"1":4,"2":2,"4294967294":7,"b":1,"a":3,"01":5,"4294967295":6}"#
        );
        assert_eq!(round_trip(r#"{"a":1,"b":2,"a":3}"#), r#"{"a":3,"b":2}"#);
    }

    #[test]
    fn reads_and_writes_what_json_does() {
        assert_eq!(
            round_trip(" [1e400, -0, 12345678901234567890, \"\\ud800\\u0001/\\/\"] "),
            r#"[null,0,12345678901234567000,"\ud800\u0001//"]"#
        );
        assert_eq!(round_trip("[1,]"), "error: Unexpected token in JSON");
        assert_eq!(round_trip("01"), "error: Unexpected token in JSON");
        assert_eq!(round_trip("\"\t\""), "error: Unexpected token in JSON");
        assert_eq!(
            round_trip("{\"a\":[{}, [], {\"b\":null}]}"),
            r#"{"a":[{},[],{"b":null}]}"#
        );
        assert_eq!(round_trip("\"😀\""), "\"😀\"");
    }

    #[test]
    fn pretty_prints_with_two_spaces() {
        let value = parse(&JsStr::from(r#"{"a":[1,{"b":[]}],"c":{}}"#)).unwrap_or(Json::Null);
        assert_eq!(
            stringify_pretty(&value).map(|text| text.to_lossy()),
            Ok(
                "{\n  \"a\": [\n    1,\n    {\n      \"b\": []\n    }\n  ],\n  \"c\": {}\n}"
                    .to_string()
            )
        );
    }

    #[test]
    fn survives_deep_nesting() {
        // On a stack the size the service gives its handler.
        let deep = std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(|| {
                let text = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
                let value = parse(&JsStr::from(text.as_str()));
                let parsed = value.is_ok();
                (parsed, value.and_then(|value| stringify(&value)).is_err())
            });
        assert!(matches!(
            deep.map(|thread| thread.join()),
            Ok(Ok((true, true)))
        ));
    }

    #[test]
    fn converts_to_a_string_as_a_template_does() {
        let value = parse(&JsStr::from(r#"[1,[2,null,"a"],{},true]"#)).unwrap_or(Json::Null);
        assert_eq!(
            to_js_string(Some(&value)),
            Ok(JsStr::from("1,2,,a,[object Object],true"))
        );
        let object = parse(&JsStr::from(r#"{"toString":1}"#)).unwrap_or(Json::Null);
        assert!(to_js_string(Some(&object)).is_err());
    }
}
