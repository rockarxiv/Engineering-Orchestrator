//! A string as JavaScript holds one: UTF-16 code units, lone surrogates included.
//!
//! `eoServer.mjs` measures, slices and trims by code unit (`slice(0, 160)`, an excerpt's radius,
//! `trim()`), and a slice can leave half a surrogate pair that `JSON.stringify` then writes as a
//! `\udXXX` escape. A Rust `String` cannot hold that half, so every piece of text this service
//! answers with is built as one of these, and only turned into UTF-8 where JavaScript would
//! (a SQL parameter, a header, a path).

use std::fmt;

/// UTF-16 code units, the way a JavaScript string is.
#[derive(Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JsStr(pub Vec<u16>);

impl fmt::Debug for JsStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_lossy())
    }
}

/// Whether a code unit is whitespace to `String.prototype.trim`: WhiteSpace and LineTerminator.
pub fn is_js_whitespace(unit: u16) -> bool {
    matches!(
        unit,
        0x0009 | 0x000A | 0x000B | 0x000C | 0x000D | 0x0020 | 0x00A0 | 0x1680 | 0x2000
            ..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

impl JsStr {
    pub fn new() -> Self {
        JsStr(Vec::new())
    }

    pub fn from_units(units: &[u16]) -> Self {
        JsStr(units.to_vec())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn units(&self) -> &[u16] {
        &self.0
    }

    /// The string as UTF-8, each lone surrogate replaced by U+FFFD — what V8 hands a native API.
    pub fn to_lossy(&self) -> String {
        String::from_utf16_lossy(&self.0)
    }

    #[cfg(test)]
    pub fn has_lone_surrogate(&self) -> bool {
        char::decode_utf16(self.0.iter().copied()).any(|decoded| decoded.is_err())
    }

    pub fn push_str(&mut self, text: &str) {
        self.0.extend(text.encode_utf16());
    }

    pub fn push_js(&mut self, text: &JsStr) {
        self.0.extend_from_slice(&text.0);
    }

    pub fn eq_str(&self, text: &str) -> bool {
        self.0.iter().copied().eq(text.encode_utf16())
    }

    pub fn starts_with_str(&self, prefix: &str) -> bool {
        let prefix: Vec<u16> = prefix.encode_utf16().collect();
        self.0.starts_with(&prefix)
    }

    pub fn ends_with_str(&self, suffix: &str) -> bool {
        let suffix: Vec<u16> = suffix.encode_utf16().collect();
        self.0.ends_with(&suffix)
    }

    /// `String.prototype.slice(from, to)` with both ends already within bounds.
    pub fn slice(&self, from: usize, to: usize) -> JsStr {
        let to = to.min(self.0.len());
        let from = from.min(to);
        JsStr(self.0[from..to].to_vec())
    }

    /// `String.prototype.trim`.
    pub fn trim(&self) -> JsStr {
        let start = self
            .0
            .iter()
            .position(|unit| !is_js_whitespace(*unit))
            .unwrap_or(self.0.len());
        let end = self
            .0
            .iter()
            .rposition(|unit| !is_js_whitespace(*unit))
            .map_or(start, |at| at + 1);
        JsStr(self.0[start..end.max(start)].to_vec())
    }

    /// `String.prototype.trimEnd`.
    pub fn trim_end(&self) -> JsStr {
        let end = self
            .0
            .iter()
            .rposition(|unit| !is_js_whitespace(*unit))
            .map_or(0, |at| at + 1);
        JsStr(self.0[..end].to_vec())
    }

    /// `String.prototype.split("\n")`.
    pub fn split_newlines(&self) -> Vec<JsStr> {
        self.0
            .split(|unit| *unit == 0x0A)
            .map(|part| JsStr(part.to_vec()))
            .collect()
    }

    /// `String.prototype.toLowerCase`: each run of well-formed text lowered as a whole (so a final
    /// sigma is seen in context), each lone surrogate left as it is.
    pub fn to_lowercase(&self) -> JsStr {
        let mut out = JsStr::new();
        let mut run = String::new();
        for decoded in char::decode_utf16(self.0.iter().copied()) {
            match decoded {
                Ok(ch) => run.push(ch),
                Err(error) => {
                    out.push_str(&run.to_lowercase());
                    run.clear();
                    out.0.push(error.unpaired_surrogate());
                }
            }
        }
        out.push_str(&run.to_lowercase());
        out
    }

    /// `"text".repeat(count)`.
    pub fn repeat_str(text: &str, count: usize) -> JsStr {
        JsStr::from(text.repeat(count).as_str())
    }

    /// `lines.join(separator)`.
    pub fn join(parts: &[JsStr], separator: &str) -> JsStr {
        let separator: Vec<u16> = separator.encode_utf16().collect();
        let mut out = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                out.extend_from_slice(&separator);
            }
            out.extend_from_slice(&part.0);
        }
        JsStr(out)
    }
}

impl From<&str> for JsStr {
    fn from(text: &str) -> Self {
        JsStr(text.encode_utf16().collect())
    }
}

impl From<String> for JsStr {
    fn from(text: String) -> Self {
        JsStr(text.encode_utf16().collect())
    }
}

impl From<&String> for JsStr {
    fn from(text: &String) -> Self {
        JsStr(text.encode_utf16().collect())
    }
}

impl From<&JsStr> for JsStr {
    fn from(text: &JsStr) -> Self {
        text.clone()
    }
}

/// One piece of a template literal.
pub enum Piece<'a> {
    Str(&'a str),
    Js(&'a JsStr),
}

impl<'a> From<&'a str> for Piece<'a> {
    fn from(text: &'a str) -> Self {
        Piece::Str(text)
    }
}

impl<'a> From<&'a String> for Piece<'a> {
    fn from(text: &'a String) -> Self {
        Piece::Str(text.as_str())
    }
}

impl<'a> From<&'a JsStr> for Piece<'a> {
    fn from(text: &'a JsStr) -> Self {
        Piece::Js(text)
    }
}

/// A template literal: the pieces, concatenated.
pub fn concat(pieces: &[Piece<'_>]) -> JsStr {
    let mut out = JsStr::new();
    for piece in pieces {
        match piece {
            Piece::Str(text) => out.push_str(text),
            Piece::Js(text) => out.push_js(text),
        }
    }
    out
}

/// `` `a${b}c` `` → `js!["a", &b, "c"]`.
#[macro_export]
macro_rules! js {
    ($($piece:expr),* $(,)?) => {
        $crate::jsstr::concat(&[$($crate::jsstr::Piece::from($piece)),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_as_javascript_does() {
        assert_eq!(JsStr::from("\u{feff} a \u{a0}").trim(), JsStr::from("a"));
        // U+0085 is Unicode whitespace but not JavaScript's.
        assert_eq!(JsStr::from("\u{85}a").trim(), JsStr::from("\u{85}a"));
        assert_eq!(JsStr::from("  ").trim(), JsStr::new());
        assert_eq!(JsStr::from("a \n").trim_end(), JsStr::from("a"));
    }

    #[test]
    fn keeps_a_lone_surrogate_through_a_slice() {
        let text = JsStr::from("a😀");
        let cut = text.slice(0, 2);
        assert_eq!(cut.0, vec![0x61, 0xD83D]);
        assert!(cut.has_lone_surrogate());
        assert_eq!(cut.to_lossy(), "a\u{fffd}");
    }

    #[test]
    fn lowers_around_a_lone_surrogate() {
        let text = JsStr(vec![0x41, 0xD800, 0x42]);
        assert_eq!(text.to_lowercase().0, vec![0x61, 0xD800, 0x62]);
    }
}
