//! JavaScript's semantics, where a ported handler must reproduce them: the TypeScript compares
//! with `===`, sorts with `<` on UTF-16 code units, converts with `Number(…)`, and its answer is
//! a JavaScript value that becomes JSON. Every function here is held to what Node answers.

use std::cmp::Ordering;

use rusqlite::types::ValueRef;
use serde_json::{Number, Value};

/// A JavaScript number as the answer carries it: `JSON.stringify` writes `NaN` and the
/// infinities as `null` and `-0` as `0`; a whole number is written without a fraction.
pub fn number(x: f64) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    if x == 0.0 {
        return Value::from(0);
    }
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
        // In range and whole, so the conversion is exact.
        #[allow(clippy::cast_possible_truncation)]
        return Value::from(x as i64);
    }
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// `Number(value)`, for what a JSON value or a stored column can hold.
pub fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => string_to_number(text),
        // `Number([])` is 0 and `Number([5])` is 5: an array converts through its text.
        Value::Array(items) => match items.as_slice() {
            [] => 0.0,
            [only] if !only.is_array() && !only.is_object() => match only {
                Value::Null => 0.0,
                other => to_number(other),
            },
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `Number(column)` for a value as better-sqlite3 hands it over.
pub fn sql_to_number(value: ValueRef<'_>) -> f64 {
    match value {
        ValueRef::Null => 0.0,
        #[allow(clippy::cast_precision_loss)]
        ValueRef::Integer(integer) => integer as f64,
        ValueRef::Real(real) => real,
        ValueRef::Text(text) => string_to_number(&String::from_utf8_lossy(text)),
        ValueRef::Blob(_) => f64::NAN,
    }
}

/// Drizzle's `integer({ mode: "boolean" })`: `Number(value) === 1`.
pub fn drizzle_bool(value: ValueRef<'_>) -> bool {
    match value {
        ValueRef::Null => false,
        other => sql_to_number(other) == 1.0,
    }
}

/// JavaScript's `StringToNumber`: trimmed; empty is 0; `Infinity` signed or not; `0x`, `0o` and
/// `0b` integers without a sign; otherwise a decimal literal, or `NaN`.
pub fn string_to_number(text: &str) -> f64 {
    let trimmed = super::js_trim(text);
    if trimmed.is_empty() {
        return 0.0;
    }
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'0' {
        let radix = match bytes[1] {
            b'x' | b'X' => Some(16),
            b'o' | b'O' => Some(8),
            b'b' | b'B' => Some(2),
            _ => None,
        };
        if let Some(radix) = radix {
            let digits = &trimmed[2..];
            return if digits.chars().all(|c| c.is_digit(radix)) {
                digits.chars().fold(0.0, |total, c| {
                    total * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
                })
            } else {
                f64::NAN
            };
        }
    }
    if is_decimal_literal(trimmed) {
        trimmed.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `StrDecimalLiteral` without `Infinity`: a sign, digits with at most one point (and at least
/// one digit), then an optional exponent with at least one digit.
fn is_decimal_literal(text: &str) -> bool {
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let mut parts = mantissa.splitn(2, '.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = digits(whole)
        && fraction.is_none_or(digits)
        && !(whole.is_empty() && fraction.is_none_or(str::is_empty));
    let exponent_ok = exponent.is_none_or(|exponent| {
        let digits_part = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !digits_part.is_empty() && digits(digits_part)
    });
    mantissa_ok && exponent_ok
}

/// `Math.round`: halves go up, toward positive infinity, and a value just under a half stays
/// down (`Math.round(0.49999999999999994)` is 0, which `floor(x + 0.5)` gets wrong).
pub fn math_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `a < b` on strings: UTF-16 code units, which is not Rust's byte order once a character is
/// outside the Basic Multilingual Plane.
pub fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `Boolean(value)`.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `text.length`: UTF-16 code units.
pub fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn converts_text_to_a_number_as_node_does() {
        let cases: [(&str, f64); 18] = [
            ("", 0.0),
            ("  ", 0.0),
            ("12", 12.0),
            (" 12 ", 12.0),
            ("1e3", 1000.0),
            ("-1.5e-3", -0.0015),
            (".5", 0.5),
            ("5.", 5.0),
            ("0x1F", 31.0),
            ("0X1f", 31.0),
            ("0b101", 5.0),
            ("0o17", 15.0),
            ("+Infinity", f64::INFINITY),
            ("-Infinity", f64::NEG_INFINITY),
            ("\u{a0}12\u{feff}", 12.0),
            ("+.5", 0.5),
            ("0.0000001", 1e-7),
            ("123456789012345678901234567890", 1.234_567_890_123_456_8e29),
        ];
        for (text, want) in cases {
            assert_eq!(string_to_number(text), want, "{text:?}");
        }
        for nan in [
            "-0x1", "infinity", "1_000", "12px", "\u{85}12", "1e", "--1", ".", "+", "e5",
        ] {
            assert!(string_to_number(nan).is_nan(), "{nan:?}");
        }
    }

    #[test]
    fn rounds_as_math_round_does() {
        for (x, want) in [
            (0.5, 1.0),
            (1.5, 2.0),
            (2.5, 3.0),
            (-0.5, 0.0),
            (-1.5, -1.0),
            (-2.5, -2.0),
            (0.499_999_999_999_999_94, 0.0),
        ] {
            assert_eq!(math_round(x), want, "{x}");
        }
    }

    #[test]
    fn orders_strings_by_utf16_code_unit() {
        let mut words = vec!["\u{ffff}", "😀", "é", "a", "B"];
        words.sort_by(|a, b| utf16_cmp(a, b));
        assert_eq!(words, ["B", "a", "é", "😀", "\u{ffff}"]);
    }

    #[test]
    fn writes_numbers_as_json_stringify_does() {
        assert_eq!(number(-0.0), json!(0));
        assert_eq!(number(f64::NAN), Value::Null);
        assert_eq!(number(f64::INFINITY), Value::Null);
        assert_eq!(number(2.0), json!(2));
        assert_eq!(number(1.5), json!(1.5));
    }

    #[test]
    fn reads_drizzle_booleans_and_truthiness_as_javascript_does() {
        assert!(drizzle_bool(ValueRef::Integer(1)));
        assert!(drizzle_bool(ValueRef::Real(1.0)));
        assert!(drizzle_bool(ValueRef::Text(b" 1 ")));
        assert!(drizzle_bool(ValueRef::Text(b"0x1")));
        assert!(!drizzle_bool(ValueRef::Integer(2)));
        assert!(!drizzle_bool(ValueRef::Text(b"yes")));
        assert!(!drizzle_bool(ValueRef::Null));
        assert!(!truthy(&json!("")));
        assert!(truthy(&json!([])));
        assert!(!truthy(&json!(0)));
        assert_eq!(to_number(&json!([5])), 5.0);
        assert_eq!(to_number(&json!([])), 0.0);
        assert_eq!(length("😀"), 2);
    }
}
