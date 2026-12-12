//! JavaScript value semantics for EO's Rust ports.
//!
//! The ports in `rust/*-rs` take the values the TypeScript originals took, as JSON, and must
//! answer exactly as the originals do — including for values the types never promised: a
//! `null` where an object was expected, a string where a number was. This crate is the one
//! place those rules live, so every port reads a property, compares two values and sorts an
//! array the way V8 does.
//!
//! Values that JSON cannot carry cross the bindings as markers, and are read here as the
//! primitives they stand for: `{"$undefined": true}`, `{"$num": "NaN"}` (and `Infinity`,
//! `-Infinity`, `-0`), and `{"$utf16": [..]}` for a string holding a lone surrogate.

#![forbid(unsafe_code)]

use serde_json::{Map, Value};
use std::borrow::Cow;

/// A JS value: `undefined`, or a JSON value (markers included).
#[derive(Clone, Debug)]
pub struct Js<'a>(Option<Cow<'a, Value>>);

/// What a [`Js`] value is, with markers resolved.
#[derive(Debug)]
pub enum Kind<'v> {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Vec<u16>),
    Array(&'v [Value]),
    Object(&'v Map<String, Value>),
}

/// The JS `undefined` marker as a JSON value.
pub fn undefined_value() -> Value {
    serde_json::json!({ "$undefined": true })
}

/// A JS number as a JSON value: NaN, the infinities and `-0` as markers.
pub fn number_value(n: f64) -> Value {
    if n.is_nan() {
        serde_json::json!({ "$num": "NaN" })
    } else if n.is_infinite() {
        serde_json::json!({ "$num": if n > 0.0 { "Infinity" } else { "-Infinity" } })
    } else if n == 0.0 && n.is_sign_negative() {
        serde_json::json!({ "$num": "-0" })
    } else if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        #[expect(clippy::cast_possible_truncation, reason = "integral and below 2^53")]
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

impl<'a> Js<'a> {
    pub const UNDEFINED: Js<'static> = Js(None);

    /// A value borrowed from the input.
    pub fn of(value: &'a Value) -> Self {
        Js(Some(Cow::Borrowed(value)))
    }

    /// A value made here.
    pub fn owned(value: Value) -> Self {
        Js(Some(Cow::Owned(value)))
    }

    /// A field read that may find nothing: missing is `undefined`.
    pub fn opt(value: Option<&'a Value>) -> Self {
        value.map_or(Js(None), Js::of)
    }

    /// The JSON value with the input's own lifetime, when it was borrowed from the input
    /// (`Js::of`/`Js::opt`), so a key or a result can point into the input instead of copying.
    pub fn input_json(&self) -> Option<&'a Value> {
        match &self.0 {
            Some(Cow::Borrowed(v)) if !is_undefined_marker(v) => Some(v),
            _ => None,
        }
    }

    /// The JSON value, or `None` for `undefined` (the marker included).
    pub fn json(&self) -> Option<&Value> {
        let v = self.0.as_deref()?;
        if is_undefined_marker(v) {
            None
        } else {
            Some(v)
        }
    }

    pub fn kind(&self) -> Kind<'_> {
        let Some(v) = self.json() else {
            return Kind::Undefined;
        };
        match v {
            Value::Null => Kind::Null,
            Value::Bool(b) => Kind::Bool(*b),
            Value::Number(n) => Kind::Number(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => Kind::String(s.encode_utf16().collect()),
            Value::Array(a) => Kind::Array(a),
            Value::Object(o) => {
                if let Some(n) = num_marker(o) {
                    Kind::Number(n)
                } else if let Some(u) = utf16_marker(o) {
                    Kind::String(u)
                } else {
                    Kind::Object(o)
                }
            }
        }
    }

    /// The value when it is a plain JSON string (not a `$utf16` marker): the fast path every
    /// comparison takes before falling back to UTF-16 code units.
    fn plain_str(&self) -> Option<&str> {
        match self.json() {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    pub fn is_undefined(&self) -> bool {
        self.json().is_none()
    }

    pub fn is_null(&self) -> bool {
        matches!(self.json(), Some(Value::Null))
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self.json(), None | Some(Value::Null))
    }

    fn nullish_name(&self) -> &'static str {
        if self.is_null() { "null" } else { "undefined" }
    }

    /// `value[key]`: throws on `null` and `undefined`, finds nothing on other primitives.
    pub fn get(&self, key: &str) -> Result<Js<'_>, String> {
        match self.kind() {
            Kind::Undefined | Kind::Null => Err(format!(
                "TypeError: Cannot read properties of {} (reading '{key}')",
                self.nullish_name()
            )),
            Kind::Object(o) => Ok(Js::opt(o.get(key))),
            Kind::Array(a) => Ok(if key == "length" {
                Js::owned(Value::from(a.len()))
            } else {
                key.parse::<usize>()
                    .ok()
                    .and_then(|i| a.get(i))
                    .map_or(Js(None), Js::of)
            }),
            Kind::String(u) => Ok(if key == "length" {
                Js::owned(Value::from(u.len()))
            } else {
                Js(None)
            }),
            _ => Ok(Js(None)),
        }
    }

    /// `const { key } = value`: the same read, with destructuring's error.
    pub fn destructure(&self, key: &str) -> Result<Js<'_>, String> {
        if self.is_nullish() {
            return Err(format!(
                "TypeError: Cannot destructure property '{key}' of 'input' as it is {}.",
                self.nullish_name()
            ));
        }
        self.get(key)
    }

    /// `const { key = fallback } = value`: the fallback only when the read is `undefined`.
    pub fn destructure_or(&self, key: &str, fallback: Value) -> Result<Js<'_>, String> {
        let v = self.destructure(key)?;
        Ok(if v.is_undefined() {
            Js::owned(fallback)
        } else {
            v
        })
    }

    /// The elements of an array an array method is called on: throws as JS does when the
    /// receiver is nullish or has no such method.
    pub fn array_for(&self, method: &str, name: &str) -> Result<&[Value], String> {
        match self.kind() {
            Kind::Array(a) => Ok(a),
            Kind::Undefined | Kind::Null => Err(format!(
                "TypeError: Cannot read properties of {} (reading '{method}')",
                self.nullish_name()
            )),
            _ => Err(format!("TypeError: {name}.{method} is not a function")),
        }
    }

    /// `list.filter(pred)`, keeping the elements as they were.
    pub fn filter(
        &self,
        name: &str,
        mut pred: impl FnMut(&Js<'_>) -> Result<bool, String>,
    ) -> Result<Vec<&Value>, String> {
        let mut kept = Vec::new();
        for item in self.array_for("filter", name)? {
            if pred(&Js::of(item))? {
                kept.push(item);
            }
        }
        Ok(kept)
    }

    /// `list.find(pred)`.
    pub fn find(
        &self,
        name: &str,
        mut pred: impl FnMut(&Js<'_>) -> Result<bool, String>,
    ) -> Result<Option<&Value>, String> {
        for item in self.array_for("find", name)? {
            if pred(&Js::of(item))? {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }

    /// `list.some(pred)`.
    pub fn some(
        &self,
        name: &str,
        mut pred: impl FnMut(&Js<'_>) -> Result<bool, String>,
    ) -> Result<bool, String> {
        for item in self.array_for("some", name)? {
            if pred(&Js::of(item))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `list.every(pred)`.
    pub fn every(
        &self,
        name: &str,
        mut pred: impl FnMut(&Js<'_>) -> Result<bool, String>,
    ) -> Result<bool, String> {
        for item in self.array_for("every", name)? {
            if !pred(&Js::of(item))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// JS truthiness.
    pub fn truthy(&self) -> bool {
        if let Some(s) = self.plain_str() {
            return !s.is_empty();
        }
        match self.kind() {
            Kind::Undefined | Kind::Null => false,
            Kind::Bool(b) => b,
            Kind::Number(n) => n != 0.0 && !n.is_nan(),
            Kind::String(u) => !u.is_empty(),
            Kind::Array(_) | Kind::Object(_) => true,
        }
    }

    /// `a === b`. Objects and arrays read from JSON are never the same object.
    pub fn strict_eq(&self, other: &Js<'_>) -> bool {
        match (self.plain_str(), other.plain_str()) {
            (Some(a), Some(b)) => return a == b,
            // A plain string never equals a non-string; a `$utf16` marker is never well-formed,
            // so it never equals a plain string either.
            (Some(_), None) | (None, Some(_)) => return false,
            (None, None) => {}
        }
        match (self.kind(), other.kind()) {
            (Kind::Undefined, Kind::Undefined) | (Kind::Null, Kind::Null) => true,
            (Kind::Bool(a), Kind::Bool(b)) => a == b,
            (Kind::Number(a), Kind::Number(b)) => a == b,
            (Kind::String(a), Kind::String(b)) => a == b,
            _ => false,
        }
    }

    /// `a === "literal"`.
    pub fn is_str(&self, literal: &str) -> bool {
        if let Some(s) = self.plain_str() {
            return s == literal;
        }
        match self.kind() {
            Kind::String(u) => u.iter().copied().eq(literal.encode_utf16()),
            _ => false,
        }
    }

    /// The string, when the value is one.
    pub fn as_string(&self) -> Option<String> {
        if let Some(s) = self.plain_str() {
            return Some(s.to_owned());
        }
        match self.kind() {
            Kind::String(u) => Some(String::from_utf16_lossy(&u)),
            _ => None,
        }
    }

    /// JS `ToNumber`, as unary `+` and `-` apply it.
    pub fn to_number(&self) -> f64 {
        match self.kind() {
            Kind::Undefined => f64::NAN,
            Kind::Null => 0.0,
            Kind::Bool(b) => f64::from(u8::from(b)),
            Kind::Number(n) => n,
            Kind::String(u) => string_to_number(&String::from_utf16_lossy(&u)),
            Kind::Array(_) | Kind::Object(_) => string_to_number(&self.to_js_string()),
        }
    }

    /// JS `ToString` for the values JSON can hold (objects as `[object Object]`).
    pub fn to_js_string(&self) -> String {
        match self.kind() {
            Kind::Undefined => "undefined".into(),
            Kind::Null => "null".into(),
            Kind::Bool(b) => b.to_string(),
            Kind::Number(n) => number_to_string(n),
            Kind::String(u) => String::from_utf16_lossy(&u),
            Kind::Array(a) => a
                .iter()
                .map(|v| {
                    let v = Js::of(v);
                    if v.is_nullish() {
                        String::new()
                    } else {
                        v.to_js_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(","),
            Kind::Object(_) => "[object Object]".into(),
        }
    }

    /// The value as JSON again, `undefined` as its marker.
    pub fn to_value(&self) -> Value {
        self.json().cloned().unwrap_or_else(undefined_value)
    }
}

fn is_undefined_marker(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == 1 && o.get("$undefined") == Some(&Value::Bool(true)))
}

fn num_marker(o: &Map<String, Value>) -> Option<f64> {
    if o.len() != 1 {
        return None;
    }
    match o.get("$num")?.as_str()? {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "-0" => Some(-0.0),
        _ => None,
    }
}

fn utf16_marker(o: &Map<String, Value>) -> Option<Vec<u16>> {
    if o.len() != 1 {
        return None;
    }
    o.get("$utf16")?
        .as_array()?
        .iter()
        .map(|u| u.as_u64().and_then(|u| u16::try_from(u).ok()))
        .collect()
}

/// JS whitespace and line terminators, as `StringToNumber` and `trim` strip them.
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{A}' | '\u{B}' | '\u{C}' | '\u{D}' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JS `StringToNumber`.
pub fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(is_js_whitespace);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return digits.chars().fold(0.0, |acc, c| {
                acc * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
            });
        }
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'+' => (1.0, &t[1..]),
        b'-' => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    if !is_decimal_literal(body) {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

/// `digits [. digits?] | . digits`, then an optional exponent.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let int = count_digits(&b[i..]);
    i += int;
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = count_digits(&b[i..]);
        i += frac;
    }
    if int == 0 && frac == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp = count_digits(&b[i..]);
        if exp == 0 {
            return false;
        }
        i += exp;
    }
    i == b.len()
}

fn count_digits(b: &[u8]) -> usize {
    b.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// JS `Number.prototype.toString()`.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // Shortest round-trip digits, as `d.ddde±x`.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let k = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let n = exp.parse::<i64>().unwrap_or(0) + 1;
    let body = if k <= n && n <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(n - k).unwrap_or(0))
        )
    } else if 0 < n && n <= 21 {
        let (a, b) = digits.split_at(usize::try_from(n).unwrap_or(0));
        format!("{a}.{b}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(usize::try_from(-n).unwrap_or(0)))
    } else {
        let e = n - 1;
        let e = if e >= 0 {
            format!("+{e}")
        } else {
            e.to_string()
        };
        let (a, b) = digits.split_at(1);
        if b.is_empty() {
            format!("{a}e{e}")
        } else {
            format!("{a}.{b}e{e}")
        }
    };
    format!("{sign}{body}")
}

/// JS `Array.prototype.sort(compare)` as V8 runs it, with a comparator that can throw.
///
/// Under 64 elements this is V8's TimSort exactly (one run, then binary insertion), so a
/// comparator that returns NaN or contradicts itself orders as V8 does, and one that throws
/// throws at the same comparison. Longer arrays use Rust's stable sort, which agrees with V8
/// for every consistent comparator.
pub fn sort<T>(
    items: &mut [T],
    mut compare: impl FnMut(&T, &T) -> Result<f64, String>,
) -> Result<(), String> {
    let mut failure: Option<String> = None;
    let mut cmp = |a: &T, b: &T| -> f64 {
        if failure.is_some() {
            return 0.0;
        }
        match compare(a, b) {
            // V8 (`SortCompareUserFn`): a comparator's NaN counts as 0.
            Ok(n) if n.is_nan() => 0.0,
            Ok(n) => n,
            Err(e) => {
                failure = Some(e);
                0.0
            }
        }
    };
    let n = items.len();
    if n >= 64 {
        items.sort_by(|a, b| {
            cmp(a, b)
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    } else if n >= 2 {
        let mut run = 2;
        let descending = cmp(&items[1], &items[0]) < 0.0;
        while run < n {
            let order = cmp(&items[run], &items[run - 1]);
            if (descending && order >= 0.0) || (!descending && order < 0.0) {
                break;
            }
            run += 1;
        }
        if descending {
            items[..run].reverse();
        }
        for start in run..n {
            let (mut left, mut right) = (0, start);
            while left < right {
                let mid = left + ((right - left) >> 1);
                if cmp(&items[start], &items[mid]) < 0.0 {
                    right = mid;
                } else {
                    left = mid + 1;
                }
            }
            items[left..=start].rotate_right(1);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// `values.sort((a, b) => a[key] - b[key])`, the comparator every engine module sorts by
/// position with.
pub fn sort_by_number_field(items: &mut [&Value], key: &str) -> Result<(), String> {
    sort(items, |a, b| {
        Ok(Js::of(a).get(key)?.to_number() - Js::of(b).get(key)?.to_number())
    })
}

/// JS `ToPrimitive` for the values JSON holds: objects and arrays become their string.
fn to_primitive<'v>(v: &Js<'v>) -> Js<'v> {
    match v.kind() {
        Kind::Array(_) | Kind::Object(_) => Js::owned(Value::String(v.to_js_string())),
        _ => v.clone(),
    }
}

/// JS `a < b` (the abstract relational comparison): two strings compare by UTF-16 code
/// units, anything else as numbers, and NaN compares false.
pub fn lt(a: &Js<'_>, b: &Js<'_>) -> bool {
    match (a.json(), b.json()) {
        (Some(Value::String(x)), Some(Value::String(y))) => {
            return x.encode_utf16().lt(y.encode_utf16());
        }
        (Some(Value::Number(x)), Some(Value::Number(y))) => {
            return x.as_f64().unwrap_or(f64::NAN) < y.as_f64().unwrap_or(f64::NAN);
        }
        _ => {}
    }
    let (pa, pb) = (to_primitive(a), to_primitive(b));
    if let (Kind::String(x), Kind::String(y)) = (pa.kind(), pb.kind()) {
        return x < y;
    }
    pa.to_number() < pb.to_number()
}

/// JS `a > b`.
pub fn gt(a: &Js<'_>, b: &Js<'_>) -> bool {
    lt(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn to_number_follows_js() {
        assert!(string_to_number("abc").is_nan());
        assert!(string_to_number("inf").is_nan());
        assert_eq!(string_to_number("  12  "), 12.0);
        assert_eq!(string_to_number(""), 0.0);
        assert_eq!(string_to_number("0x1F"), 31.0);
        assert_eq!(string_to_number("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(string_to_number(".5e1"), 5.0);
        assert!(string_to_number("5.").eq(&5.0));
        assert!(string_to_number("-0x1").is_nan());
        assert_eq!(Js::of(&json!([7])).to_number(), 7.0);
        assert!(Js::of(&json!({"a": 1})).to_number().is_nan());
        assert_eq!(Js::of(&json!([])).to_number(), 0.0);
        assert_eq!(Js::of(&json!(null)).to_number(), 0.0);
        assert!(Js::UNDEFINED.to_number().is_nan());
    }

    #[test]
    fn numbers_print_as_js() {
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(1e-7), "1e-7");
        assert_eq!(number_to_string(123.456), "123.456");
        assert_eq!(number_to_string(0.000_001), "0.000001");
        assert_eq!(number_to_string(-0.0), "0");
        assert_eq!(number_to_string(100.0), "100");
    }

    #[test]
    fn property_reads_throw_only_on_nullish() {
        assert!(Js::of(&json!(null)).get("a").is_err());
        assert!(Js::UNDEFINED.get("a").is_err());
        assert!(Js::of(&json!(3)).get("a").unwrap().is_undefined());
        assert_eq!(Js::of(&json!("ab")).get("length").unwrap().to_number(), 2.0);
    }

    #[test]
    fn relational_comparison() {
        assert!(gt(&Js::of(&json!("9")), &Js::of(&json!("10"))));
        assert!(gt(&Js::of(&json!(10)), &Js::of(&json!("9"))));
        assert!(!gt(&Js::UNDEFINED, &Js::of(&json!(1))));
        assert!(gt(&Js::of(&json!(["2"])), &Js::of(&json!("10"))));
        assert!(gt(&Js::of(&json!(1)), &Js::of(&json!(null))));
    }

    #[test]
    fn strict_equality() {
        assert!(Js::UNDEFINED.strict_eq(&Js::UNDEFINED));
        assert!(!Js::of(&json!({})).strict_eq(&Js::of(&json!({}))));
        assert!(!Js::of(&json!({"$num": "NaN"})).strict_eq(&Js::of(&json!({"$num": "NaN"}))));
        assert!(Js::of(&json!({"$num": "-0"})).strict_eq(&Js::of(&json!(0))));
        assert!(!Js::of(&json!(null)).strict_eq(&Js::UNDEFINED));
    }

    #[test]
    fn a_nan_comparison_counts_as_equal() {
        // A descending run [3, 2] then NaN: V8 reads NaN as 0, which ends the run there.
        let vals = [
            json!({"p": 3}),
            json!({"p": 2}),
            json!({"p": "x"}),
            json!({"p": 1}),
        ];
        let mut refs: Vec<&Value> = vals.iter().collect();
        sort_by_number_field(&mut refs, "p").unwrap();
        let order: Vec<_> = refs.iter().map(|v| v["p"].clone()).collect();
        assert_eq!(order, vec![json!(1), json!(2), json!(3), json!("x")]);
    }

    #[test]
    fn sort_matches_v8_on_nan() {
        let vals = [json!({"p": 2}), json!({"p": "x"}), json!({"p": 1})];
        let mut refs: Vec<&Value> = vals.iter().collect();
        sort_by_number_field(&mut refs, "p").unwrap();
        // V8: [2, "x", 1] with NaN comparisons treated as "not less".
        let order: Vec<_> = refs.iter().map(|v| v["p"].clone()).collect();
        assert_eq!(order, vec![json!(2), json!("x"), json!(1)]);
        let bad = [json!(null), json!({"p": 1})];
        let mut refs: Vec<&Value> = bad.iter().collect();
        assert!(sort_by_number_field(&mut refs, "p").is_err());
    }
}
