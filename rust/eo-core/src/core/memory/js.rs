//! What `memory/` and `trials/` lean on of JavaScript itself, held to what Node does: property
//! reads on JSON entities, `===`, `String(x)`, `JSON.stringify` (compact and indented), the
//! order `Object.values` walks, `toLocaleString("en-US")` and `toISOString()`.
//!
//! Copied from the finished ports rather than reinvented (rust/RULES.md): the key order is
//! `ported::agents_writes`', the grouping is `desktop-memory-rs`'s `locale_number`, the date is
//! Howard Hinnant's `civil_from_days` as `core-registry-core-rs` has it.

use std::cmp::Ordering;

use eo_js::Js;
use serde_json::{Map, Value};

use crate::core::store::Thrown;

/// `value[key]`, where `value` is an object holding `key` (not `undefined`).
pub fn get<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    value
        .as_object()
        .and_then(|fields| fields.get(key))
        .filter(|found| !crate::core::unported::is_undefined(found))
}

/// `value[key]` as a string, where it is one.
pub fn text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    get(value, key).and_then(Value::as_str)
}

/// `value[key] ?? ""`-style: the string, or `String(x)` of whatever else is there.
pub fn string(value: &Value, key: &str) -> String {
    get(value, key).map_or_else(|| "undefined".into(), to_string)
}

/// `String(x)`.
pub fn to_string(value: &Value) -> String {
    Js::of(value).to_js_string()
}

/// `value[key] === null`.
pub fn is_null(value: &Value, key: &str) -> bool {
    matches!(get(value, key), Some(Value::Null))
}

/// `value[key] == null` (`undefined` or `null`).
pub fn is_nullish(value: &Value, key: &str) -> bool {
    matches!(get(value, key), None | Some(Value::Null))
}

/// `Boolean(value[key])`.
pub fn truthy(value: &Value, key: &str) -> bool {
    get(value, key).is_some_and(|found| Js::of(found).truthy())
}

/// `Number(value[key])`, for a field that holds a number.
pub fn number(value: &Value, key: &str) -> f64 {
    get(value, key).map_or(f64::NAN, |found| Js::of(found).to_number())
}

/// `a === b`.
pub fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    Js::opt(a).strict_eq(&Js::opt(b))
}

/// A number as JavaScript holds it, written as JSON.
pub fn js_number(x: f64) -> Value {
    crate::ported::js::number(x)
}

/// An array's elements, or none.
pub fn items(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// `a < b` on strings (UTF-16 code units).
pub fn less(a: &str, b: &str) -> bool {
    crate::ported::js::utf16_cmp(a, b) == Ordering::Less
}

/// `text.length`.
pub fn length(text: &str) -> usize {
    crate::ported::js::length(text)
}

/// A gated port's error, thrown as the TypeScript would have thrown it: the ports write a
/// JavaScript error as `String(error)` (`TypeError: …`), and what a caller of the TypeScript
/// reads is its `message`.
pub fn thrown(message: String) -> Thrown {
    for name in [
        "TypeError: ",
        "RangeError: ",
        "SyntaxError: ",
        "ReferenceError: ",
    ] {
        if let Some(said) = message.strip_prefix(name) {
            return Thrown(said.to_owned());
        }
    }
    Thrown(message)
}

/// An object's own keys in the order JavaScript walks them: integer keys ascending, then the
/// rest as written.
pub fn js_keys(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index_of = |key: &str| -> Option<u32> {
        let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());
        if !canonical || !key.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        key.parse::<u32>().ok().filter(|index| *index < u32::MAX)
    };
    let mut indices: Vec<(u32, (&String, &Value))> = fields
        .iter()
        .filter_map(|(key, value)| index_of(key).map(|index| (index, (key, value))))
        .collect();
    indices.sort_by_key(|(index, _)| *index);
    let mut keys: Vec<(&String, &Value)> = indices.into_iter().map(|(_, pair)| pair).collect();
    keys.extend(fields.iter().filter(|(key, _)| index_of(key).is_none()));
    keys
}

/// `JSON.stringify(value)`.
pub fn stringify(value: &Value) -> String {
    crate::ported::agents_writes::js_stringify(value)
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    pretty(value, 0, &mut out);
    out
}

fn pretty(value: &Value, depth: usize, out: &mut String) {
    let indent = |depth: usize| "  ".repeat(depth);
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => {
            let x = number.as_f64().unwrap_or(f64::NAN);
            out.push_str(&if x.is_finite() {
                eo_js::number_to_string(x)
            } else {
                "null".into()
            });
        }
        Value::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
        Value::Array(elements) if elements.is_empty() => out.push_str("[]"),
        Value::Array(elements) => {
            out.push_str("[\n");
            for (index, element) in elements.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&indent(depth + 1));
                pretty(element, depth + 1, out);
            }
            out.push('\n');
            out.push_str(&indent(depth));
            out.push(']');
        }
        Value::Object(fields) if fields.is_empty() => out.push_str("{}"),
        Value::Object(fields) => {
            out.push_str("{\n");
            for (index, (key, item)) in js_keys(fields).into_iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&indent(depth + 1));
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push_str(": ");
                pretty(item, depth + 1, out);
            }
            out.push('\n');
            out.push_str(&indent(depth));
            out.push('}');
        }
    }
}

/// `(n).toLocaleString("en-US")`: grouped, at most three decimals, rounded half away from zero,
/// from the number's shortest digits (`desktop-memory-rs`'s `locale_number`).
pub fn locale_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    let sign = if n.is_sign_negative() && n != 0.0 {
        "-"
    } else {
        ""
    };
    if n.is_infinite() {
        return format!("{sign}∞");
    }
    let sci = format!("{:e}", n.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    let digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|d| d - b'0')
        .collect();
    let point = exp + 1;
    let digit = |i: i64| {
        usize::try_from(i)
            .ok()
            .and_then(|i| digits.get(i))
            .copied()
            .unwrap_or(0)
    };
    let mut whole: Vec<u8> = (0..point.max(0)).map(digit).collect();
    let mut frac: Vec<u8> = (point..point + 3).map(digit).collect();
    if digit(point + 3) >= 5 {
        let mut carry = true;
        for d in frac.iter_mut().rev().chain(whole.iter_mut().rev()) {
            if !carry {
                break;
            }
            *d += 1;
            carry = *d == 10;
            if carry {
                *d = 0;
            }
        }
        if carry {
            whole.insert(0, 1);
        }
    }
    while frac.last() == Some(&0) {
        frac.pop();
    }
    let whole: String = if whole.is_empty() {
        "0".into()
    } else {
        whole.iter().map(|d| char::from(b'0' + d)).collect()
    };
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push('.');
        out.extend(frac.iter().map(|d| char::from(b'0' + d)));
    }
    out
}

/// `new Date(ms).toISOString()`, for a time between the years 0 and 9999.
pub fn iso_string(ms: f64) -> String {
    const MS_PER_DAY: i64 = 86_400_000;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a time in milliseconds, whole"
    )]
    let ms = ms as i64;
    let days = ms.div_euclid(MS_PER_DAY);
    let of_day = ms.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000
    )
}

/// Howard Hinnant's `civil_from_days`: the date of a day counted from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// A JS `Map` or `Set` as rust/RULES.md's marker hands it over: its entries, in order.
pub fn marker_entries<'v>(value: Option<&'v Value>, tag: &str) -> &'v [Value] {
    value
        .and_then(Value::as_object)
        .and_then(|fields| fields.get(tag))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `map.get(key)` of a `{"$map": [[k, v]..]}` marker.
pub fn map_get<'v>(map: Option<&'v Value>, key: &Value) -> Option<&'v Value> {
    marker_entries(map, "$map")
        .iter()
        .find(|pair| {
            pair.get(0)
                .is_some_and(|k| Js::of(k).strict_eq(&Js::of(key)))
        })
        .and_then(|pair| pair.get(1))
}

/// `set.has(key)` of a `{"$set": [..]}` marker.
pub fn set_has(set: Option<&Value>, key: &Value) -> bool {
    marker_entries(set, "$set")
        .iter()
        .any(|member| Js::of(member).strict_eq(&Js::of(key)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dates_and_numbers_are_written_as_node_writes_them() {
        assert_eq!(iso_string(1_750_086_400_000.0), "2025-06-16T15:06:40.000Z");
        assert_eq!(iso_string(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(locale_number(35_767.0), "35,767");
        assert_eq!(locale_number(1200.5), "1,200.5");
        assert_eq!(locale_number(0.0), "0");
    }

    #[test]
    fn an_indented_stringify_is_node_s() {
        assert_eq!(
            stringify_pretty(&json!({ "b": [1, { "c": [] }], "2": {}, "1": 0.5 })),
            "{\n  \"1\": 0.5,\n  \"2\": {},\n  \"b\": [\n    1,\n    {\n      \"c\": []\n    }\n  ]\n}"
        );
    }

    #[test]
    fn maps_and_sets_are_read_from_their_markers() {
        let map = json!({ "$map": [["a", 1], ["b", 2]] });
        assert_eq!(map_get(Some(&map), &json!("b")), Some(&json!(2)));
        assert_eq!(map_get(Some(&map), &json!("c")), None);
        assert!(set_has(Some(&json!({ "$set": ["x"] })), &json!("x")));
        assert!(!set_has(None, &json!("x")));
    }
}
