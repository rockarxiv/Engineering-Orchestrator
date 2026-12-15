//! The Rust port of `apps/desktop/src/main/mcpHost/`'s pure exports: the text every MCP tool
//! answers with (`render.ts`), the narrowing parameters read tools take (`narrow.ts`), the
//! boundary's legacy spelling (`legacyNames.ts`), item keys (`itemKeys.ts`), the guides
//! (`guides.ts`) and the two pure sentences `catalog.ts` exports.
//!
//! A faithful translation: every value is read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. The rest of the directory (the
//! server, the dispatcher, the HTTP door) stays in TypeScript.

#![forbid(unsafe_code)]

/// `actionOptions` and `answerOptions`, as `rust/core-schemas-commentoptions-rs` ports them.
#[path = "../../core-schemas-commentoptions-rs/src/port.rs"]
pub mod comment_options;
/// `deprecatedToolName`, as `rust/core-deprecations-rs` ports it.
#[path = "../../core-deprecations-rs/src/port.rs"]
pub mod deprecations;
/// `describeJobTrigger`, as `rust/core-schemas-jobs-rs` ports it.
#[path = "../../core-schemas-jobs-rs/src/port.rs"]
pub mod jobs;
/// The machine-specific warnings, as `rust/core-machinespecific-rs` ports them.
#[path = "../../core-machinespecific-rs/src/port.rs"]
pub mod machine_specific;
/// `reservedMcpServerName`, as `rust/core-schemas-mcpservers-rs` ports it.
#[path = "../../core-schemas-mcpservers-rs/src/port.rs"]
pub mod mcp_servers;
/// `messageHandledWords`, as `rust/core-messages-rs` ports it.
#[path = "../../core-messages-rs/src/port.rs"]
pub mod messages;
/// `skillAuthorLabel`, as `rust/core-schemas-skills-rs` ports it.
#[path = "../../core-schemas-skills-rs/src/port.rs"]
pub mod skills;
/// `specFields`, as `rust/core-schemas-specshape-rs` ports it.
#[path = "../../core-schemas-specshape-rs/src/port.rs"]
pub mod spec_shape;
/// `watchNeverGivesUp` and `watchDurationWords`, as `rust/core-watch-rs` ports them.
#[path = "../../core-watch-rs/src/port.rs"]
pub mod watch;

use eo_js::{Js, Kind, gt, is_js_whitespace, lt, number_to_string, number_value, undefined_value};
use serde_json::{Map, Value, json};
use std::borrow::Cow;

type R<T> = Result<T, String>;

// ── JS semantics this unit needs beyond eo-js ───────────────────────

/// `${value}`.
fn t(v: &Js<'_>) -> String {
    v.to_js_string()
}

/// `${value[key]}`.
fn s(v: &Js<'_>, key: &str) -> R<String> {
    Ok(t(&v.get(key)?))
}

/// `${value ?? fallback}`.
fn or(v: &Js<'_>, fallback: &str) -> String {
    if v.is_nullish() {
        fallback.to_owned()
    } else {
        t(v)
    }
}

/// `value[key] === null`.
fn null(v: &Js<'_>, key: &str) -> R<bool> {
    Ok(v.get(key)?.is_null())
}

/// `value[key]` is truthy.
fn yes(v: &Js<'_>, key: &str) -> R<bool> {
    Ok(v.get(key)?.truthy())
}

/// `value === n`.
fn is_n(v: &Js<'_>, n: f64) -> bool {
    matches!(v.kind(), Kind::Number(x) if x == n)
}

/// `value > n`.
fn gt_n(v: &Js<'_>, n: f64) -> bool {
    gt(v, &Js::owned(number_value(n)))
}

/// `value === 1 ? one : many`.
fn one<'w>(v: &Js<'_>, one: &'w str, many: &'w str) -> &'w str {
    if is_n(v, 1.0) { one } else { many }
}

/// `value.length === 0`.
fn empty(v: &Js<'_>) -> R<bool> {
    Ok(is_n(&v.get("length")?, 0.0))
}

/// `value.map(f)`.
fn map<T>(v: &Js<'_>, mut f: impl FnMut(&Js<'_>) -> R<T>) -> R<Vec<T>> {
    v.array_for("map", "value")?
        .iter()
        .map(|x| f(&Js::of(x)))
        .collect()
}

/// `value.filter(pred)`, the elements kept.
fn keep<'v>(v: &'v Js<'_>, pred: impl FnMut(&Js<'_>) -> R<bool>) -> R<Vec<&'v Value>> {
    v.filter("value", pred)
}

/// One element as `Array.prototype.join` writes it.
fn elem(x: &Js<'_>) -> String {
    if x.is_nullish() { String::new() } else { t(x) }
}

/// `value.join(sep)`.
fn join(v: &Js<'_>, sep: &str) -> R<String> {
    Ok(v.array_for("join", "value")?
        .iter()
        .map(|x| elem(&Js::of(x)))
        .collect::<Vec<_>>()
        .join(sep))
}

/// `for (const each of value)`: arrays by element, strings by code point.
fn iterate<'v>(value: &'v Js<'_>) -> R<Vec<Js<'v>>> {
    match value.kind() {
        Kind::Array(items) => Ok(items.iter().map(Js::of).collect()),
        Kind::String(units) => Ok(char::decode_utf16(units)
            .map(|c| Js::owned(Value::String(c.map_or('\u{FFFD}', |c| c).to_string())))
            .collect()),
        _ => Err("TypeError: value is not iterable".into()),
    }
}

/// The string a string method is called on, or the error calling it on anything else throws.
fn text(v: &Js<'_>, method: &str) -> R<String> {
    if let Some(s) = v.as_string() {
        return Ok(s);
    }
    v.get(method)?;
    Err(format!("TypeError: value.{method} is not a function"))
}

/// `value.trim()`.
fn trim(v: &Js<'_>) -> R<String> {
    Ok(text(v, "trim")?.trim_matches(is_js_whitespace).to_owned())
}

/// `value.split("\n")[0] ?? ""`.
fn first_line(v: &Js<'_>) -> R<String> {
    Ok(text(v, "split")?
        .split('\n')
        .next()
        .unwrap_or("")
        .to_owned())
}

/// `value.split("\n").map((line) => `${before}${line}`).join("\n")`.
fn indented(v: &Js<'_>, before: &str) -> R<String> {
    Ok(text(v, "split")?
        .split('\n')
        .map(|line| format!("{before}{line}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// `value.replaceAll("\n", "\n  ")`.
fn body_indented(v: &Js<'_>) -> R<String> {
    Ok(text(v, "replaceAll")?.replace('\n', "\n  "))
}

/// `value ?? []` / `value ?? {}`.
fn or_value<'v>(v: Js<'v>, fallback: Value) -> Js<'v> {
    if v.is_nullish() {
        Js::owned(fallback)
    } else {
        v
    }
}

/// `typeof value === "object" && value !== null && !Array.isArray(value)`.
fn is_record(v: &Js<'_>) -> bool {
    matches!(v.kind(), Kind::Object(_))
}

/// A Map, Set, Date, bytes or bigint carried as a marker: not a plain object.
fn special(o: &Map<String, Value>) -> bool {
    o.len() == 1
        && o.keys().next().is_some_and(|k| {
            matches!(
                k.as_str(),
                "$map" | "$set" | "$date" | "$bytes" | "$buffer" | "$bigint"
            )
        })
}

/// A string of one UTF-16 code unit, lone surrogates as their marker.
fn unit_string(unit: u16) -> Value {
    String::from_utf16(&[unit]).map_or_else(|_| json!({ "$utf16": [unit] }), Value::String)
}

/// `Object.entries(value)`.
fn entries<'a>(v: &'a Js<'_>) -> R<Vec<(String, Js<'a>)>> {
    match v.kind() {
        Kind::Undefined | Kind::Null => {
            Err("TypeError: Cannot convert undefined or null to object".into())
        }
        Kind::Object(o) if !special(o) => {
            Ok(o.iter().map(|(k, x)| (k.clone(), Js::of(x))).collect())
        }
        Kind::Array(a) => Ok(a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), Js::of(x)))
            .collect()),
        Kind::String(u) => Ok(u
            .iter()
            .enumerate()
            .map(|(i, c)| (i.to_string(), Js::owned(unit_string(*c))))
            .collect()),
        _ => Ok(Vec::new()),
    }
}

/// `{ ...value }`: own enumerable properties, a string's code units, nothing of a primitive.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) if !special(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| (i.to_string(), unit_string(*unit)))
            .collect(),
        _ => Map::new(),
    }
}

/// `Object.hasOwn(value, key)`.
fn has_own(v: &Js<'_>, key: &str) -> R<bool> {
    match v.kind() {
        Kind::Undefined | Kind::Null => {
            Err("TypeError: Cannot convert undefined or null to object".into())
        }
        Kind::Object(o) => Ok(!special(o) && o.contains_key(key)),
        Kind::Array(a) => Ok(key == "length" || key.parse::<usize>().is_ok_and(|i| i < a.len())),
        Kind::String(u) => Ok(key == "length" || key.parse::<usize>().is_ok_and(|i| i < u.len())),
        _ => Ok(false),
    }
}

/// SameValueZero, the equality `Set#has` and `Array#includes` use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// `value.includes(x)`: membership on an array, a substring on a string.
fn includes(v: &Js<'_>, x: &Js<'_>) -> R<bool> {
    match v.kind() {
        Kind::Array(a) => Ok(a.iter().any(|held| same_value_zero(&Js::of(held), x))),
        Kind::String(_) => Ok(text(v, "includes")?.contains(&t(x))),
        _ => {
            v.get("includes")?;
            Err("TypeError: value.includes is not a function".into())
        }
    }
}

/// JS `a + b`: concatenation once either side is (or becomes) a string, else addition.
fn js_add(a: &Js<'_>, b: &Js<'_>) -> Value {
    let stringy =
        |v: &Js<'_>| matches!(v.kind(), Kind::String(_) | Kind::Array(_) | Kind::Object(_));
    if stringy(a) || stringy(b) {
        Value::String(a.to_js_string() + &b.to_js_string())
    } else {
        number_value(a.to_number() + b.to_number())
    }
}

/// `Math.round(x)`.
fn math_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// The decimal digits of `x >= 0` to `places`, rounding a tie away from zero.
fn fixed_digits(x: f64, places: usize) -> String {
    let exact = format!("{x:.1100}");
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = exact.get(point + 1 + places..).unwrap_or("");
    let tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    if !tie {
        return format!("{x:.places$}");
    }
    let kept = exact.get(..point + 1 + places).unwrap_or(&exact);
    let mut digits: Vec<u8> = kept.bytes().filter(u8::is_ascii_digit).collect();
    round_up(&mut digits);
    let digits = String::from_utf8_lossy(&digits).into_owned();
    let (int, frac) = digits.split_at(digits.len() - places);
    if places == 0 {
        int.to_owned()
    } else {
        format!("{int}.{frac}")
    }
}

/// Adds one to a run of decimal digits, growing it on a carry out of the first.
fn round_up(digits: &mut Vec<u8>) -> bool {
    for d in digits.iter_mut().rev() {
        if *d == b'9' {
            *d = b'0';
        } else {
            *d += 1;
            return false;
        }
    }
    digits.insert(0, b'1');
    true
}

/// `x.toFixed(places)`.
fn to_fixed(x: f64, places: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{}", fixed_digits(x.abs(), places))
}

/// `x.toPrecision(precision)`.
fn to_precision(x: f64, precision: usize) -> String {
    if !x.is_finite() {
        return number_to_string(x);
    }
    let p = precision.max(1);
    let sign = if x < 0.0 { "-" } else { "" };
    let (digits, e) = if x == 0.0 {
        ("0".repeat(p), 0)
    } else {
        let sci = format!("{:.1100e}", x.abs());
        let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
        let all: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
        let mut digits = all[..p.min(all.len())].to_vec();
        let mut e = exp.parse::<i64>().unwrap_or(0);
        if all.get(p).is_some_and(|d| *d >= b'5') && round_up(&mut digits) {
            digits.pop();
            e += 1;
        }
        (String::from_utf8_lossy(&digits).into_owned(), e)
    };
    let p = i64::try_from(p).unwrap_or(i64::MAX);
    let body = if e < -6 || e >= p {
        let (a, b) = digits.split_at(1);
        let point = if b.is_empty() {
            String::new()
        } else {
            format!(".{b}")
        };
        format!("{a}{point}e{}{}", if e >= 0 { "+" } else { "-" }, e.abs())
    } else if e == p - 1 {
        digits
    } else if e >= 0 {
        let (a, b) = digits.split_at(usize::try_from(e + 1).unwrap_or(0));
        format!("{a}.{b}")
    } else {
        format!(
            "0.{}{digits}",
            "0".repeat(usize::try_from(-(e + 1)).unwrap_or(0))
        )
    };
    format!("{sign}{body}")
}

/// `x.toLocaleString("en-US")` for a number: grouped, at most three decimals, a tie away
/// from zero, on the shortest digits that round-trip (as ICU reads a double).
fn locale_number(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "∞" } else { "-∞" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let shortest = format!("{:e}", x.abs());
    let (mantissa, exp) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let point = exp.parse::<i64>().unwrap_or(0) + 1;
    // The digits as integer and fraction, the fraction cut to three places.
    let width = usize::try_from(point.max(0)).unwrap_or(0);
    let lead = usize::try_from((-point).max(0)).unwrap_or(0);
    let mut all = vec![b'0'; lead];
    all.extend_from_slice(&digits);
    while all.len() < width + 4 {
        all.push(b'0');
    }
    let mut kept = all[..width + 3].to_vec();
    if all[width + 3] >= b'5' && round_up(&mut kept) {
        return locale_join(sign, &kept[..width + 1], &kept[width + 1..]);
    }
    locale_join(sign, &kept[..width], &kept[width..])
}

fn locale_join(sign: &str, int: &[u8], frac: &[u8]) -> String {
    let int = String::from_utf8_lossy(int);
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let frac = String::from_utf8_lossy(frac);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

/// `value.toLocaleString("en-US")` for any value.
fn to_locale(v: &Js<'_>) -> R<String> {
    match v.kind() {
        Kind::Number(n) => Ok(locale_number(n)),
        Kind::Undefined | Kind::Null => {
            v.get("toLocaleString")?;
            Ok(String::new())
        }
        Kind::Array(a) => Ok(a
            .iter()
            .map(|x| {
                let x = Js::of(x);
                if x.is_nullish() {
                    Ok(String::new())
                } else {
                    to_locale(&x)
                }
            })
            .collect::<R<Vec<_>>>()?
            .join(",")),
        _ => Ok(t(v)),
    }
}

/// `value.toPrecision(3)` for any value.
fn precision_of(v: &Js<'_>) -> R<String> {
    match v.kind() {
        Kind::Number(n) => Ok(to_precision(n, 3)),
        _ => {
            v.get("toPrecision")?;
            Err("TypeError: value.toPrecision is not a function".into())
        }
    }
}

/// `new Date(at).toISOString()`.
fn iso_string(at: f64) -> R<String> {
    if !at.is_finite() || at.abs() > 8.64e15 {
        return Err("RangeError: Invalid time value".into());
    }
    #[expect(clippy::cast_possible_truncation, reason = "time-clipped to ±8.64e15")]
    let t = at.trunc() as i64;
    let days = t.div_euclid(86_400_000);
    let ms = t.rem_euclid(86_400_000);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{}{:06}", if year < 0 { '-' } else { '+' }, year.abs())
    };
    Ok(format!(
        "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    ))
}

/// `new Date(value).toISOString()` for the values a Date is made from here.
fn date_iso(v: &Js<'_>) -> R<String> {
    iso_string(match v.kind() {
        Kind::Number(n) => n,
        Kind::Null => 0.0,
        Kind::Bool(b) => f64::from(u8::from(b)),
        _ => f64::NAN,
    })
}

/// UTC to the second (`stamp` in render.ts).
fn stamp(ms: &Js<'_>) -> String {
    match ms.kind() {
        Kind::Number(n) if n.is_finite() && n.abs() <= 8.64e15 => {
            iso_string(n).map_or_else(|_| "unknown".into(), |iso| format!("{}Z", &iso[..19]))
        }
        _ => "unknown".into(),
    }
}

/// `$${(cents / 100).toFixed(2)}`.
fn money(cents: &Js<'_>) -> String {
    format!("${}", to_fixed(cents.to_number() / 100.0, 2))
}

/// `JSON.stringify(value)`; `None` where it writes nothing.
fn json_of(value: &Js<'_>) -> R<Option<String>> {
    let mut out = String::new();
    Ok(stringify(value, &mut out)?.then_some(out))
}

/// `${JSON.stringify(value)}`.
fn json_text(value: &Js<'_>) -> R<String> {
    Ok(json_of(value)?.unwrap_or_else(|| "undefined".into()))
}

/// `JSON.stringify(value).length`, in UTF-16 code units.
fn json_len(value: &Js<'_>) -> R<f64> {
    match json_of(value)? {
        Some(text) => Ok(utf16_len(&text)),
        None => Err("TypeError: Cannot read properties of undefined (reading 'length')".into()),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a string's length is far below 2^53"
)]
fn utf16_len(text: &str) -> f64 {
    text.encode_utf16().count() as f64
}

fn stringify(value: &Js<'_>, out: &mut String) -> R<bool> {
    if let Some(o) = value
        .json()
        .and_then(Value::as_object)
        .filter(|o| special(o))
    {
        match o.iter().next() {
            Some((tag, Value::String(d))) if tag == "$date" && d == "Invalid" => {
                out.push_str("null");
            }
            Some((tag, Value::String(d))) if tag == "$date" => {
                write_string(&d.encode_utf16().collect::<Vec<_>>(), out);
            }
            Some((tag, _)) if tag == "$bigint" => {
                return Err("TypeError: Do not know how to serialize a BigInt".into());
            }
            _ => out.push_str("{}"),
        }
        return Ok(true);
    }
    match value.kind() {
        Kind::Undefined => return Ok(false),
        Kind::Null => out.push_str("null"),
        Kind::Bool(b) => out.push_str(if b { "true" } else { "false" }),
        Kind::Number(n) if n.is_finite() => out.push_str(&number_to_string(n)),
        Kind::Number(_) => out.push_str("null"),
        Kind::String(u) => write_string(&u, out),
        Kind::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                out.push_str(if i > 0 { "," } else { "" });
                if !stringify(&Js::of(item), out)? {
                    out.push_str("null");
                }
            }
            out.push(']');
        }
        Kind::Object(o) => {
            out.push('{');
            let mut first = true;
            for (k, inner) in o {
                let mut field = String::new();
                write_string(&k.encode_utf16().collect::<Vec<_>>(), &mut field);
                field.push(':');
                if stringify(&Js::of(inner), &mut field)? {
                    out.push_str(if first { "" } else { "," });
                    out.push_str(&field);
                    first = false;
                }
            }
            out.push('}');
        }
    }
    Ok(true)
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
fn write_string(units: &[u16], out: &mut String) {
    out.push('"');
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

/// `lines.length === 0 ? empty : lines.join("\n")`.
fn list(lines: Vec<String>, empty: &str) -> String {
    if lines.is_empty() {
        empty.to_owned()
    } else {
        lines.join("\n")
    }
}

/// `versionLabel(number)` from @eo/core: `v${number}`.
fn version_label(number: &Js<'_>) -> String {
    format!("v{}", t(number))
}

/// A sentence that is a field's own value where the original returns one as it is.
fn raw(v: &Js<'_>) -> Value {
    v.to_value()
}

/// `value ?? fallback`, as the value itself.
fn raw_or(v: &Js<'_>, fallback: &str) -> Value {
    if v.is_nullish() {
        Value::from(fallback)
    } else {
        v.to_value()
    }
}

// ── toolSchema.ts ───────────────────────────────────────────────────

/// Every channel of the IPC contract, by name, space-separated.
const IPC_CHANNELS: &str = "app:getVersion costs:getForItem costs:getDaily items:list items:get items:earlierComments items:getSections items:brief items:resolveKey items:waitSteps runs:list runs:summary runs:listEvents inbox:list messages:answer messages:dismiss mentions:open agents:list work:submitPlan work:submitItem comments:post attachments:stage attachments:discard attachments:preview attachments:delete items:addAttachments items:removeAttachment comments:setPinned comments:delete items:update items:move items:moveToVersion items:decide items:hold items:resume items:claim items:takeOver items:authority items:assign items:delete runs:steps runs:live runs:cancel engine:pause engine:resume engine:status settings:get settings:set jira:pull items:listArchived items:setArchived items:setOutput assist:open assist:new assist:openUpdateConflict assist:clear assist:list assist:reorder assist:resume assist:remove assist:removeMany assist:send assist:stop assist:settings assist:prewarm assist:suggestionUsed assist:withdraw assist:earlier assist:fork assist:answer assist:approve assist:proposal assist:draft assist:approveDesign assist:draftPublished assist:publishOnRecord assist:publishNew assist:approveAndPublish assist:publishTrial assist:applyChange assist:card assist:applyCard scenario:open scenario:clear scenario:send scenario:answer scenario:apply registry:get roleActions:save roleActions:delete roleActions:inspect agents:listDetailed agents:save agents:customise projects:staffing agents:archive agents:delete agents:setBinding pipelines:list pipelines:create pipelines:update pipelines:setWebhookUnattended pipelines:delete pipelineSteps:list pipeline:save pipeline:moveStepItems pipeline:versions pipeline:updateConflict pipeline:templateStatus pipeline:keepOwnVersion pipeline:validate pipelines:divergence pipelines:suggest pipelines:discardEdits modules:list modules:save modules:approve modules:archive moduleVersions:list moduleVersions:get moduleVersions:restore moduleTests:list moduleTests:save moduleTests:delete moduleTests:run pipelines:export pipelines:importPreflight pipelines:import moduleSecrets:list moduleSecrets:set moduleSecrets:clear environmentVariables:list environmentVariables:set environmentVariables:clear mcpServers:list mcpServers:save mcpServers:setEnabled mcpServers:archive mcpServers:setSecret connectors:list connectors:connectToken connectors:disconnect mcpServers:clearSecret skills:list skills:save skills:setEnabled skills:archive skills:setLocked skills:versions skills:restoreVersion agentAttachments:list agentAttachments:set cliTools:list cliTools:save cliTools:archive cliTools:restore agentCliTools:list agentCliTools:set agentCliTools:assign providers:capabilities providers:sandbox mcp:getStatus mcp:setConfig mcp:regenerateToken repositoryIntelligence:getConfig repositoryIntelligence:setConfig repositoryIntelligence:initializeRepositoryIndex repositoryIntelligence:syncRepositoryIndex repositoryIntelligence:rebuildRepositoryIndex itemTypes:list itemTypes:create itemTypes:update itemTypes:delete guards:get guards:set repositories:list projects:list projects:create projects:update projects:setActive projects:addProject projects:removeProject projects:delete projects:archive projects:restore repositories:create repositories:update repositories:remove workspaces:list workspaces:create workspaces:update workspaces:remove jiraConnections:list jiraConnections:save jiraConnections:remove jira:connect jira:disconnect jira:test jira:fields jira:saveConfig jira:search jira:preview jira:import forge:detect jira:statuses jira:saveStatusMap jira:saveTransitionFields jira:outbox jobs:list jobs:get jobs:update jobs:create jobs:runNow jobs:delete jobs:pause jobs:resume jobs:cost jobs:events jobs:checks jobs:regenerateSecret jobs:testEvent gallery:list gallery:preview gallery:use gallery:needs gallery:staffRole gallery:attachWorkspace firstRun:state firstRun:setMode gallery:openFirstItemChat gallery:staffAssistant firstRun:finish firstRun:tourState firstRun:tourSeen people:list people:me people:invite people:setAdmin auth:acceptInvitation auth:signIn devices:list devices:revoke groups:save groups:delete steps:setOwner policy:get policy:save policy:setSecret policy:clearSecret sections:list sections:publishPreflight sections:publish suggestions:create suggestions:detail record:work record:renew record:release record:apply record:attachment record:spend record:createItem record:sendMessage record:handleMessage record:handleMessageFor record:messages record:updateItemType record:changeDependencies record:updateConflictChat record:updateConflict record:templateStatus record:resolveUpdateConflict record:memory record:memoryConsolidations record:restoreMemoryConsolidation record:restoreSkillVersion record:adopt record:changes memory:list memory:search memory:get memory:add memory:edit memory:retire memory:restore memory:consolidations memory:consolidateNow memory:restoreConsolidation session:status sync:status guards:runMemory session:signIn session:signOut projects:undecided projects:keepLocal projects:moveToRecord connectors:connectOAuth updates:status updates:check updates:download updates:install updates:openReleasePage dialog:pickDirectory attachments:pick attachments:open attachments:save items:exportOutput canvas:window canvas:open canvas:close canvas:ask canvas:state debug:getMode debug:setMode debug:window debug:runs window:state window:titleBar view:publish view:current mcp:detectClients mcp:registerWith worktrees:list worktrees:release sideCalls:smallModels sideCalls:setSmallModel planUsage:get runtime:status runtime:describe runtime:install runtime:setAutomaticUpdates runtime:setEnabled runtime:remove runtime:startSignIn runtime:submitSignInCode runtime:cancelSignIn runtime:signInWithApiKey runtime:removeApiKey jobs:placement moduleSecrets:reveal modules:readiness mcpServers:revealSecret cliTools:detect cliTools:draft"; // recorded-literal: the keys of ipcContract from @eo/core

/// The channels whose request schema is `z.void()`.
const VOID_CHANNELS: &str = "app:getVersion agents:list engine:resume engine:status settings:get assist:open assist:new assist:clear assist:list registry:get agents:listDetailed mcp:getStatus mcp:regenerateToken repositoryIntelligence:getConfig guards:get repositories:list jiraConnections:list gallery:list firstRun:state firstRun:finish firstRun:tourState firstRun:tourSeen people:list devices:list sections:list session:status sync:status guards:runMemory session:signOut projects:undecided updates:status updates:check updates:download updates:install updates:openReleasePage attachments:pick canvas:ask canvas:state debug:getMode debug:window debug:runs window:state view:current mcp:detectClients sideCalls:smallModels planUsage:get"; // recorded-literal: the void requests of ipcContract from @eo/core

/// Port of `isVoidChannel` (`apps/desktop/src/main/mcpHost/toolSchema.ts:26`):
/// `ipcContract[channel].request.def.type === "void"`, which throws for a name the contract
/// does not have.
pub fn is_void_channel(channel: Value) -> Result<bool, String> {
    let name = t(&Js::of(&channel));
    if !IPC_CHANNELS.split(' ').any(|known| known == name) {
        return Err("TypeError: Cannot read properties of undefined (reading 'request')".into());
    }
    Ok(VOID_CHANNELS.split(' ').any(|void| void == name))
}

/// Port of `inputSchemaFor` (`apps/desktop/src/main/mcpHost/toolSchema.ts:118`).
///
/// Only `z.void()` is answered here: every other schema goes through `z.toJSONSchema`, which
/// reads zod's own internals off a schema instance, and no value the bindings carry is one —
/// so it throws, as zod does for a plain object.
pub fn input_schema_for(schema: Value) -> Result<Value, String> {
    let schema = Js::of(&schema);
    if schema.get("def")?.get("type")?.is_str("void") {
        return Ok(json!({ "type": "object", "properties": {}, "additionalProperties": false }));
    }
    Err("TypeError: Cannot read properties of undefined (reading 'def')".into())
}

// ── itemKeys.ts ─────────────────────────────────────────────────────

/// The arguments that hold an item's id, in either spelling.
const ITEM_ID_ARGUMENTS: [&str; 2] = ["itemId", "ticketId"];

const KEY_ACCEPTED_PROPERTY: &str = "The ticket's id, or its key such as EO-486.";

/// `(schema["properties"] ?? {})`.
fn properties_of<'a>(schema: &'a Js<'_>) -> R<Js<'a>> {
    Ok(or_value(schema.get("properties")?, json!({})))
}

/// Port of `itemIdArgumentsOf` (`apps/desktop/src/main/mcpHost/itemKeys.ts:40`).
pub fn item_id_arguments_of(schema: Value) -> Result<Vec<String>, String> {
    let schema = Js::of(&schema);
    let properties = properties_of(&schema)?;
    let mut found = Vec::new();
    for name in ITEM_ID_ARGUMENTS {
        if has_own(&properties, name)? {
            found.push(name.to_owned());
        }
    }
    Ok(found)
}

/// Port of `withKeyAcceptingProperties` (`apps/desktop/src/main/mcpHost/itemKeys.ts:46`).
pub fn with_key_accepting_properties(schema: Value, names: Value) -> Result<Value, String> {
    let schema = Js::of(&schema);
    let mut properties = spread(&properties_of(&schema)?);
    let names = Js::of(&names);
    for name in iterate(&names)? {
        let name = t(&name);
        let property = Js::opt(properties.get(&name));
        if matches!(property.kind(), Kind::Object(_) | Kind::Array(_)) {
            let mut described = spread(&property);
            described.insert("description".into(), json!(KEY_ACCEPTED_PROPERTY));
            properties.insert(name, Value::Object(described));
        }
    }
    let mut out = spread(&schema);
    out.insert("properties".into(), Value::Object(properties));
    Ok(Value::Object(out))
}

// ── legacyNames.ts ──────────────────────────────────────────────────

/// The keys KAN-145 renamed, to the spelling the boundary still speaks.
const TO_LEGACY: [(&str, &str); 10] = [
    ("item", "ticket"),
    ("items", "tickets"),
    ("itemId", "ticketId"),
    ("itemKey", "ticketKey"),
    ("itemState", "ticketState"),
    ("itemTitle", "ticketTitle"),
    ("itemTypeLabel", "ticketTypeLabel"),
    ("itemCount", "ticketCount"),
    ("perItemAttemptLimit", "perTicketAttemptLimit"),
    ("perItemBudgetCents", "perTicketBudgetCents"),
];

/// `TO_LEGACY[key] ?? key`.
fn legacy(key: &str) -> &str {
    TO_LEGACY
        .iter()
        .find(|(current, _)| *current == key)
        .map_or(key, |(_, old)| old)
}

/// Port of `boundaryArguments` (`apps/desktop/src/main/mcpHost/legacyNames.ts:178`).
///
/// A schema is renamed only when it is a `z.ZodObject`, and no value the bindings carry is
/// one, so every schema that reaches this is handed back untranslated, as the original hands
/// back any other non-object schema.
pub fn boundary_arguments(schema: Value, spelling: String) -> Result<Value, String> {
    let _ = spelling;
    Ok(json!({ "advertised": schema.clone(), "accepts": schema, "translated": false }))
}

/// Port of `toLegacyShape` (`apps/desktop/src/main/mcpHost/legacyNames.ts:277`).
pub fn to_legacy_shape(value: Value) -> Result<Value, String> {
    Ok(legacy_shape(&value))
}

fn legacy_shape(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(legacy_shape).collect()),
        Value::Object(o) if is_record(&Js::of(value)) && !special(o) => Value::Object(
            o.iter()
                .map(|(key, held)| (legacy(key).to_owned(), legacy_shape(held)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

// ── guides.ts ───────────────────────────────────────────────────────

/// A template literal's text: `\X` is `X`.
fn template(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

/// `GUIDES`: name, title, description and body.
const GUIDES: [(&str, &str, &str, &str); 4] = [
    (
        "eo_orient",
        "How EO is put together",
        "The model and vocabulary EO's tools assume, and which of its refusals are by design. Read this first.",
        ORIENT,
    ),
    (
        "eo_submit_work",
        "Handing work over to EO",
        "Which submit tool fits which shape of work, and what a plan or a ticket has to carry to be accepted and worked well.",
        SUBMIT_WORK,
    ),
    (
        "eo_change_pipeline",
        "Changing a pipeline safely",
        "Steps, routes, result keys, sentinels and entry rules — and why pipeline_save replaces the whole graph.",
        CHANGE_PIPELINE,
    ),
    (
        "eo_unblock",
        "Why work is not moving",
        "Working back from a still board: the engine, the inbox, a parked run, an open dependency.",
        UNBLOCK,
    ),
];

/// Port of `guideNamed` (`apps/desktop/src/main/mcpHost/guides.ts:594`).
pub fn guide_named(name: String) -> Result<Option<Value>, String> {
    Ok(GUIDES
        .iter()
        .find(|guide| guide.0 == name)
        .map(|&(name, title, description, body)| {
            json!({ "name": name, "title": title, "description": description, "body": template(body) })
        }))
}

// ── catalog.ts ──────────────────────────────────────────────────────

/// `ownSpelling`: `/^items?_/`, or a tool born in the item vocabulary.
fn own_spelling(name: &str) -> &'static str {
    let item = name
        .strip_prefix("item")
        .is_some_and(|rest| rest.starts_with('_') || rest.starts_with("s_"));
    if item || matches!(name, "runs_list" | "runs_summary" | "memories_search") {
        "item"
    } else {
        "ticket"
    }
}

/// Port of `advertisedSpelling` (`apps/desktop/src/main/mcpHost/catalog.ts:483`).
pub fn advertised_spelling(name: String) -> Result<String, String> {
    let deprecated = deprecations::deprecated_tool_name(name.clone())?;
    Ok(if deprecated.is_null() {
        own_spelling(&name)
    } else {
        "item"
    }
    .to_owned())
}

/// Port of `describeAgentRemoval` (`apps/desktop/src/main/mcpHost/catalog.ts:2648`).
pub fn describe_agent_removal(impact: Value) -> Result<String, String> {
    let impact = Js::of(&impact);
    let mut parts = Vec::new();
    let runs = impact.get("activeRuns")?;
    if gt_n(&runs.get("length")?, 0.0) {
        let keys = map(&runs, |run| Ok(elem(&run.get("itemKey")?)))?;
        parts.push(format!(
            "{} is working on {} now; confirming cancels that run.",
            s(&impact, "agentName")?,
            keys.join(", ")
        ));
    }
    if yes(&impact, "lastSystemAgent")? {
        parts.push(
            "It is the last enabled system agent: the Assistant will have nobody to answer."
                .to_owned(),
        );
    }
    Ok(parts.join(" "))
}

// ── narrow.ts ───────────────────────────────────────────────────────

/// The five parameters, in the order they are advertised.
const NARROWING_KEYS: [&str; 5] = ["fields", "where", "sort", "limit", "offset"];

/// The largest page one call can ask for.
const MAX_LIMIT: f64 = 1000.0;

/// How many characters a read answer may run to before EO cuts it to a page.
const ANSWER_BUDGET: f64 = 40_000.0;

const WHERE_OPERATORS: [&str; 9] = [
    "eq", "ne", "in", "contains", "gt", "gte", "lt", "lte", "exists",
];

const OPERATOR_LIST: &str = "eq, ne, in, contains, gt, gte, lt, lte or exists";

const EMPTY_PATH: &str = "A path cannot be empty: name a field, such as `key` or `stepName`.";

/// Port of `narrowingKeysFor` (`apps/desktop/src/main/mcpHost/narrow.ts:127`).
pub fn narrowing_keys_for(list: Option<String>) -> Result<Vec<Value>, String> {
    let keys: &[&str] = if list.is_none() {
        &NARROWING_KEYS[..1]
    } else {
        &NARROWING_KEYS
    };
    Ok(keys.iter().map(|key| json!(key)).collect())
}

/// `NARROWING_PROPERTIES[key]`: what `z.toJSONSchema(NarrowingSchema, { io: "input" })`
/// advertises for each parameter.
fn narrowing_property(key: &str) -> Value {
    let path =
        |description: &str| json!({ "type": "string", "minLength": 1, "description": description });
    match key {
        "fields" => json!({
            "description": concat!(
                "Keep only these dot paths in the answer, through lists — such as [\"tickets.key\", \"tickets.stepName\"]. A path that ",
                "matches nothing is named in the summary rather than refused.",
            ),
            "minItems": 1,
            "type": "array",
            "items": { "type": "string", "minLength": 1 },
        }),
        "where" => json!({
            "description": "Keep only the list's elements matching every one of these conditions. Paths are relative to one element.",
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "path": path("Where in one list element to look, as a dot path such as `stepName` or `parentKey`."),
                    "op": {
                        "type": "string",
                        "enum": WHERE_OPERATORS,
                        "description": concat!(
                            "eq and ne compare exactly; in takes an array and matches any of it; contains is a case-insensitive substring on ",
                            "text and membership on an array; gt, gte, lt and lte order numbers and text (ISO dates order as text); exists ",
                            "matches a value that is present and not null, or with value false one that is absent or null.",
                        ),
                    },
                    "value": {
                        "description": "What to compare with: any JSON value. An array for in; true or false for exists, which defaults to true.",
                    },
                },
                "required": ["path", "op"],
                "additionalProperties": false,
            },
        }),
        "sort" => json!({
            "description": "Order the list by one field. Elements without it come last either way.",
            "type": "object",
            "properties": {
                "path": path("The field to order by, relative to one list element."),
                "direction": { "default": "asc", "type": "string", "enum": ["asc", "desc"] },
            },
            "required": ["path"],
            "additionalProperties": false,
        }),
        "limit" => json!({
            "description": format!("At most this many of the list's elements, up to {}.", locale_number(MAX_LIMIT)),
            "type": "integer",
            "minimum": 0,
            "maximum": MAX_LIMIT,
        }),
        _ => json!({
            "description": "Skip this many of the list's elements first. The answer's nextOffset is the value to send for the next page.",
            "type": "integer",
            "minimum": 0,
            "maximum": (1_u64 << 53) - 1,
        }),
    }
}

/// Port of `withNarrowingProperties` (`apps/desktop/src/main/mcpHost/narrow.ts:148`).
pub fn with_narrowing_properties(schema: Value, list: Option<String>) -> Result<Value, String> {
    let schema = Js::of(&schema);
    let properties = or_value(schema.get("properties")?, json!({}));
    let mut added = Map::new();
    for key in narrowing_keys_for(list)? {
        let key = t(&Js::of(&key));
        if !has_own(&properties, &key)? {
            let property = narrowing_property(&key);
            added.insert(key, property);
        }
    }
    let mut merged = spread(&properties);
    merged.extend(added);
    let mut out = spread(&schema);
    out.insert("properties".into(), Value::Object(merged));
    Ok(Value::Object(out))
}

/// One zod issue: where, and what it says.
struct Issue {
    path: Vec<Value>,
    message: String,
    /// Whether the schema's own checks still run after it.
    continues: bool,
}

/// What one zod schema made of a value: its output (absent for `undefined`) and its issues.
type Parsed = (Option<Value>, Vec<Issue>);

/// One key of an object schema: its name, whether it is optional, and its parse.
type ShapeKey<'f> = (&'f str, bool, &'f dyn Fn(&Js<'_>, &[Value]) -> Parsed);

fn issue(path: &[Value], message: impl Into<String>, continues: bool) -> Issue {
    Issue {
        path: path.to_vec(),
        message: message.into(),
        continues,
    }
}

fn at(path: &[Value], key: impl Into<Value>) -> Vec<Value> {
    let mut out = path.to_vec();
    out.push(key.into());
    out
}

/// What zod's `parsedType` and its English locale call a received value.
fn received(v: &Js<'_>) -> String {
    match v.kind() {
        Kind::Undefined => "undefined".into(),
        Kind::Null => "null".into(),
        Kind::Bool(_) => "boolean".into(),
        Kind::Number(n) if n.is_nan() => "NaN".into(),
        Kind::Number(_) => "number".into(),
        Kind::String(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(o) if special(o) => match o.keys().next().map(String::as_str) {
            Some("$map") => "Map",
            Some("$set") => "Set",
            Some("$date") => "Date",
            Some("$bigint") => "bigint",
            Some("$buffer") => "Buffer",
            _ => "Uint8Array",
        }
        .into(),
        Kind::Object(_) => "object".into(),
    }
}

fn invalid_type(path: &[Value], expected: &str, v: &Js<'_>) -> Issue {
    let got = match v.kind() {
        Kind::Number(n) if n.is_infinite() => number_to_string(n),
        _ => received(v),
    };
    issue(
        path,
        format!("Invalid input: expected {expected}, received {got}"),
        false,
    )
}

/// `PathSchema`: a non-empty string.
fn parse_path(v: &Js<'_>, path: &[Value]) -> Parsed {
    match v.kind() {
        Kind::String(u) if u.is_empty() => {
            (Some(v.to_value()), vec![issue(path, EMPTY_PATH, true)])
        }
        Kind::String(_) => (Some(v.to_value()), Vec::new()),
        _ => (None, vec![invalid_type(path, "string", v)]),
    }
}

/// `z.number().int(...).min(0, ...)` with an optional `.max(...)`.
fn parse_count(v: &Js<'_>, path: &[Value], name: &str, max: Option<f64>) -> Parsed {
    let n = match v.kind() {
        Kind::Number(n) if n.is_finite() => n,
        _ => return (None, vec![invalid_type(path, "number", v)]),
    };
    let whole = format!("{name} is a whole number.");
    if n.fract() != 0.0 {
        return (Some(v.to_value()), vec![issue(path, whole, false)]);
    }
    let mut issues = Vec::new();
    // `Number.MAX_SAFE_INTEGER`, the bound zod's int check holds a number to.
    if n.abs() > 2_f64.powi(53) - 1.0 {
        issues.push(issue(path, whole, true));
    }
    if n < 0.0 {
        issues.push(issue(path, format!("{name} cannot be negative."), true));
    }
    if let Some(max) = max.filter(|max| n > *max) {
        issues.push(issue(
            path,
            format!(
                "{name} is at most {}; page with offset for more.",
                locale_number(max)
            ),
            true,
        ));
    }
    (Some(v.to_value()), issues)
}

/// An object schema's shape: each key's parse, in the shape's order; `strict` reports the
/// keys it does not declare.
fn parse_object(
    v: &Js<'_>,
    path: &[Value],
    shape: &[ShapeKey<'_>],
    strict: bool,
) -> (Option<Map<String, Value>>, Vec<Issue>) {
    let Kind::Object(input) = v.kind() else {
        return (None, vec![invalid_type(path, "object", v)]);
    };
    let mut out = Map::new();
    let mut issues = Vec::new();
    for (key, optional, parse) in shape {
        let present = input.contains_key(*key);
        let value = Js::opt(input.get(*key));
        if !present && *optional {
            continue;
        }
        let (parsed, found) = parse(&value, &at(path, *key));
        let failed = !found.is_empty();
        issues.extend(found);
        if !present && !*optional {
            continue;
        }
        if let Some(parsed) = parsed {
            out.insert((*key).to_owned(), parsed);
        } else if present && !failed {
            out.insert((*key).to_owned(), undefined_value());
        }
    }
    if strict {
        let unknown: Vec<String> = input
            .keys()
            .filter(|k| !shape.iter().any(|(key, _, _)| key == k))
            .map(|k| format!("\"{k}\""))
            .collect();
        if !unknown.is_empty() {
            let plural = if unknown.len() > 1 { "s" } else { "" };
            issues.push(issue(
                path,
                format!("Unrecognized key{plural}: {}", unknown.join(", ")),
                true,
            ));
        }
    }
    (Some(out), issues)
}

fn aborted(issues: &[Issue]) -> bool {
    issues.iter().any(|i| !i.continues)
}

/// `ConditionSchema`: a strict `{ path, op, value? }` and its refinement.
fn parse_condition(v: &Js<'_>, path: &[Value]) -> Parsed {
    let op = |v: &Js<'_>, path: &[Value]| -> Parsed {
        if WHERE_OPERATORS.iter().any(|op| v.is_str(op)) {
            return (Some(v.to_value()), Vec::new());
        }
        let shown = json_of(v)
            .ok()
            .flatten()
            .unwrap_or_else(|| "undefined".into());
        let message = format!("{shown} is not an operator EO knows. Use one of {OPERATOR_LIST}.");
        (None, vec![issue(path, message, false)])
    };
    let value = |v: &Js<'_>, _: &[Value]| -> Parsed { (v.json().cloned(), Vec::new()) };
    let (out, mut issues) = parse_object(
        v,
        path,
        &[
            ("path", false, &parse_path),
            ("op", false, &op),
            ("value", true, &value),
        ],
        true,
    );
    let Some(out) = out else {
        return (None, issues);
    };
    if !aborted(&issues) {
        let op = Js::opt(out.get("op"));
        let value = Js::opt(out.get("value"));
        let at_value = at(path, "value");
        let op_name = t(&op);
        if op.is_str("exists") {
            if !value.is_undefined() && !matches!(value.kind(), Kind::Bool(_)) {
                issues.push(issue(
                    &at_value,
                    "exists takes true or false, or no value at all for true.",
                    true,
                ));
            }
        } else if value.is_undefined() {
            issues.push(issue(
                &at_value,
                format!("{op_name} needs a value to compare with."),
                true,
            ));
        } else {
            if op.is_str("in") && !matches!(value.kind(), Kind::Array(_)) {
                issues.push(issue(
                    &at_value,
                    "in takes an array of the values to match.",
                    true,
                ));
            }
            let ordering = ["gt", "gte", "lt", "lte"].iter().any(|o| op.is_str(o));
            if ordering && !matches!(value.kind(), Kind::Number(_) | Kind::String(_)) {
                issues.push(issue(
                    &at_value,
                    format!("{op_name} compares numbers or text, so its value must be a number or a string."),
                    true,
                ));
            }
        }
    }
    (Some(Value::Object(out)), issues)
}

/// `z.array(element)` with an optional `.min(1, message)`.
fn parse_array(
    v: &Js<'_>,
    path: &[Value],
    element: &dyn Fn(&Js<'_>, &[Value]) -> Parsed,
    min_one: Option<&str>,
) -> Parsed {
    let Kind::Array(items) = v.kind() else {
        return (None, vec![invalid_type(path, "array", v)]);
    };
    let mut out = Vec::new();
    let mut issues = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let (parsed, found) = element(&Js::of(item), &at(path, i));
        out.push(parsed.unwrap_or_else(undefined_value));
        issues.extend(found);
    }
    if let Some(message) = min_one.filter(|_| items.is_empty() && !aborted(&issues)) {
        issues.push(issue(path, message, true));
    }
    (Some(Value::Array(out)), issues)
}

/// `NarrowingSchema.safeParse(taken)`.
fn parse_narrowing(taken: &Js<'_>) -> (Option<Map<String, Value>>, Vec<Issue>) {
    let fields = |v: &Js<'_>, path: &[Value]| {
        parse_array(
            v,
            path,
            &parse_path,
            Some("fields needs at least one path; omit it to keep everything."),
        )
    };
    let conditions = |v: &Js<'_>, path: &[Value]| parse_array(v, path, &parse_condition, None);
    let sort = |v: &Js<'_>, path: &[Value]| -> Parsed {
        let direction = |v: &Js<'_>, path: &[Value]| -> Parsed {
            if v.is_undefined() {
                (Some(json!("asc")), Vec::new())
            } else if v.is_str("asc") || v.is_str("desc") {
                (Some(v.to_value()), Vec::new())
            } else {
                (None, vec![issue(path, "direction is asc or desc.", false)])
            }
        };
        let (out, issues) = parse_object(
            v,
            path,
            &[
                ("path", false, &parse_path),
                ("direction", true, &direction),
            ],
            true,
        );
        let out = out.map(|mut out| {
            if !out.contains_key("direction") {
                out.insert("direction".into(), json!("asc"));
            }
            Value::Object(out)
        });
        (out, issues)
    };
    let limit = |v: &Js<'_>, path: &[Value]| parse_count(v, path, "limit", Some(MAX_LIMIT));
    let offset = |v: &Js<'_>, path: &[Value]| parse_count(v, path, "offset", None);
    parse_object(
        taken,
        &[],
        &[
            ("fields", true, &fields),
            ("where", true, &conditions),
            ("sort", true, &sort),
            ("limit", true, &limit),
            ("offset", true, &offset),
        ],
        false,
    )
}

/// `describeIssue`: `where[0].value: message`.
fn describe_issue(issue: &Issue) -> String {
    let mut place = String::new();
    for (index, part) in issue.path.iter().enumerate() {
        match part {
            Value::Number(n) => place.push_str(&format!("[{n}]")),
            Value::String(s) if index == 0 => place.push_str(s),
            other => place.push_str(&format!(".{}", t(&Js::of(other)))),
        }
    }
    if place.is_empty() {
        issue.message.clone()
    } else {
        format!("{place}: {}", issue.message)
    }
}

/// Port of `splitArguments` (`apps/desktop/src/main/mcpHost/narrow.ts:169`).
pub fn split_arguments(args: Value, keys: Value) -> Result<Value, String> {
    let record = Js::of(&args);
    if !is_record(&record) {
        return Ok(json!({ "ok": true, "narrowing": null, "rest": record.to_value() }));
    }
    let keys = Js::of(&keys);
    let mut present = Vec::new();
    for key in keys.array_for("filter", "keys")? {
        let key = t(&Js::of(key));
        if !record.get(&key)?.is_undefined() {
            present.push(key);
        }
    }
    if present.is_empty() {
        return Ok(json!({ "ok": true, "narrowing": null, "rest": args }));
    }
    let mut rest = spread(&record);
    let mut taken = Map::new();
    for key in &present {
        taken.insert(key.clone(), record.get(key)?.to_value());
        rest.shift_remove(key);
    }
    let taken = Value::Object(taken);
    let (parsed, issues) = parse_narrowing(&Js::of(&taken));
    if !issues.is_empty() {
        let issues: Vec<String> = issues.iter().map(describe_issue).collect();
        return Ok(json!({ "ok": false, "issues": issues }));
    }
    Ok(json!({ "ok": true, "narrowing": parsed.map_or(Value::Null, Value::Object), "rest": rest }))
}

/// A dot path as the answer spells it on the wire.
fn wire_segments(path: &Js<'_>) -> R<Vec<String>> {
    Ok(text(path, "split")?
        .split('.')
        .map(|segment| legacy(segment).to_owned())
        .collect())
}

/// What sits at a path inside one value, through arrays; `None` is `undefined`.
fn value_at<'v>(value: Option<&'v Value>, segments: &[String]) -> Option<Cow<'v, Value>> {
    let value = value.filter(|v| !Js::of(v).is_undefined())?;
    let Some((head, tail)) = segments.split_first() else {
        return Some(Cow::Borrowed(value));
    };
    match value {
        Value::Array(items) => Some(Cow::Owned(Value::Array(
            items
                .iter()
                .filter_map(|element| value_at(Some(element), segments).map(Cow::into_owned))
                .collect(),
        ))),
        Value::Object(o) if is_record(&Js::of(value)) => value_at(o.get(head), tail),
        _ => None,
    }
}

fn js_at<'v>(found: &'v Option<Cow<'_, Value>>) -> Js<'v> {
    Js::opt(found.as_deref())
}

/// `sameValue` in narrow.ts: identical, or two objects with the same JSON.
fn same_value(a: &Js<'_>, b: &Js<'_>) -> R<bool> {
    if a.strict_eq(b) {
        return Ok(true);
    }
    let object = |v: &Js<'_>| matches!(v.kind(), Kind::Object(_) | Kind::Array(_));
    if !object(a) || !object(b) {
        return Ok(false);
    }
    Ok(json_of(a)? == json_of(b)?)
}

/// `ordered` in narrow.ts.
fn ordered(a: &Js<'_>, b: &Js<'_>) -> Option<f64> {
    match (a.kind(), b.kind()) {
        (Kind::Number(x), Kind::Number(y)) => Some(x - y),
        (Kind::String(_), Kind::String(_)) => Some(if lt(a, b) {
            -1.0
        } else if gt(a, b) {
            1.0
        } else {
            0.0
        }),
        _ => None,
    }
}

/// Port of `matches` (`apps/desktop/src/main/mcpHost/narrow.ts:231`).
pub fn matches(element: Value, condition: Value) -> Result<Value, String> {
    Ok(match condition_holds(&element, &Js::of(&condition))? {
        Some(held) => Value::Bool(held),
        None => undefined_value(),
    })
}

/// Whether one element meets one condition; `None` for an operator nothing handles.
fn condition_holds(element: &Value, condition: &Js<'_>) -> R<Option<bool>> {
    let found = value_at(Some(element), &wire_segments(&condition.get("path")?)?);
    let actual = js_at(&found);
    let op = condition.get("op")?;
    let value = condition.get("value")?;
    let op = op.as_string().unwrap_or_default();
    let ordering = |test: fn(f64) -> bool| ordered(&actual, &value).is_some_and(test);
    Ok(Some(match op.as_str() {
        "exists" => {
            let present = !actual.is_nullish();
            if matches!(value.kind(), Kind::Bool(false)) {
                !present
            } else {
                present
            }
        }
        "eq" => same_value(&actual, &value)?,
        "ne" => !same_value(&actual, &value)?,
        "in" => match value.kind() {
            Kind::Array(candidates) => {
                let mut any = false;
                for candidate in candidates {
                    if same_value(&actual, &Js::of(candidate))? {
                        any = true;
                        break;
                    }
                }
                any
            }
            _ => false,
        },
        "contains" => match (actual.kind(), value.kind()) {
            (Kind::Array(held), _) => {
                let mut any = false;
                for each in held {
                    if same_value(&Js::of(each), &value)? {
                        any = true;
                        break;
                    }
                }
                any
            }
            (Kind::String(_), Kind::String(_) | Kind::Number(_) | Kind::Bool(_)) => t(&actual)
                .to_lowercase()
                .contains(&t(&value).to_lowercase()),
            _ => false,
        },
        "gt" => ordering(|o| o > 0.0),
        "gte" => ordering(|o| o >= 0.0),
        "lt" => ordering(|o| o < 0.0),
        "lte" => ordering(|o| o <= 0.0),
        _ => return Ok(None),
    }))
}

fn sort_list(list: Vec<Value>, sort: &Js<'_>) -> R<Vec<Value>> {
    let segments = wire_segments(&sort.get("path")?)?;
    let sign = if sort.get("direction")?.is_str("desc") {
        -1.0
    } else {
        1.0
    };
    let mut keyed: Vec<(Value, Option<Value>)> = list
        .into_iter()
        .map(|element| {
            let key = value_at(Some(&element), &segments).map(Cow::into_owned);
            (element, key)
        })
        .collect();
    eo_js::sort(&mut keyed, |a, b| {
        let (ka, kb) = (Js::opt(a.1.as_ref()), Js::opt(b.1.as_ref()));
        let (a_missing, b_missing) = (ka.is_nullish(), kb.is_nullish());
        if a_missing || b_missing {
            return Ok(if a_missing == b_missing {
                0.0
            } else if a_missing {
                1.0
            } else {
                -1.0
            });
        }
        let order = match ordered(&ka, &kb) {
            Some(order) => order,
            None => {
                let (ja, jb) = (json_of(&ka)?, json_of(&kb)?);
                ordered(&Js::owned(json!(ja)), &Js::owned(json!(jb))).unwrap_or(0.0)
            }
        };
        Ok(sign * order)
    })?;
    Ok(keyed.into_iter().map(|(element, _)| element).collect())
}

/// The paths `fields` names, as a trie: `whole` where a path ended.
#[derive(Default)]
struct PathTree {
    whole: bool,
    children: Vec<(String, PathTree)>,
}

/// Whether a path names anything in `value`. An empty list cannot say, so it is taken as yes.
fn path_exists(value: &Js<'_>, segments: &[String]) -> bool {
    let Some((head, tail)) = segments.split_first() else {
        return !value.is_undefined();
    };
    match value.kind() {
        Kind::Array(items) => {
            items.is_empty() || items.iter().any(|e| path_exists(&Js::of(e), segments))
        }
        Kind::Object(o) if !special(o) => {
            o.contains_key(head) && path_exists(&Js::opt(o.get(head)), tail)
        }
        _ => false,
    }
}

/// `value` with only the paths in `tree` kept; `None` is `OMIT`.
fn project(value: &Value, tree: &PathTree) -> Option<Value> {
    if tree.whole {
        return Some(value.clone());
    }
    match value {
        Value::Array(items) => {
            let kept: Vec<Value> = items.iter().filter_map(|e| project(e, tree)).collect();
            (items.is_empty() || !kept.is_empty()).then_some(Value::Array(kept))
        }
        Value::Object(o) if is_record(&Js::of(value)) => {
            let mut out = Map::new();
            for (segment, below) in &tree.children {
                if special(o) || !o.contains_key(segment) {
                    continue;
                }
                if let Some(kept) = o.get(segment).and_then(|held| project(held, below)) {
                    out.insert(segment.clone(), kept);
                }
            }
            Some(Value::Object(out))
        }
        _ => None,
    }
}

fn select_fields(data: &Value, fields: &Js<'_>) -> R<(Value, Vec<String>)> {
    let mut tree = PathTree::default();
    let mut unknown = Vec::new();
    for path in iterate(fields)? {
        let segments = wire_segments(&path)?;
        if !path_exists(&Js::of(data), &segments) {
            unknown.push(t(&path));
            continue;
        }
        let mut node = &mut tree;
        for segment in segments {
            let at = match node.children.iter().position(|(s, _)| *s == segment) {
                Some(at) => at,
                None => {
                    node.children.push((segment, PathTree::default()));
                    node.children.len() - 1
                }
            };
            node = &mut node.children[at].1;
        }
        node.whole = true;
    }
    let projected = project(data, &tree);
    let data = match projected {
        Some(v @ Value::Object(_)) if is_record(&Js::of(&v)) => v,
        _ => json!({}),
    };
    Ok((data, unknown))
}

/// The last segment of the list's path, as a noun for the summary.
fn noun(list: &str) -> R<String> {
    let segments = wire_segments(&Js::owned(json!(list)))?;
    Ok(segments.last().cloned().unwrap_or_else(|| list.to_owned()))
}

/// `{ text: `${summary}\n${JSON.stringify(data)}`, data }`.
fn render_answer(summary: &str, data: Value) -> R<Value> {
    let text = format!("{summary}\n{}", json_text(&Js::of(&data))?);
    Ok(json!({ "text": text, "data": data }))
}

fn list_in(data: &Value, list: &str) -> R<Option<Vec<Value>>> {
    let found = value_at(Some(data), &wire_segments(&Js::owned(json!(list)))?);
    Ok(match found.map(Cow::into_owned) {
        Some(Value::Array(items)) => Some(items),
        _ => None,
    })
}

fn with_list(data: &Value, segments: &[String], replacement: Value) -> R<Value> {
    let Some((head, tail)) = segments.split_first() else {
        return Ok(data.clone());
    };
    let js = Js::of(data);
    if tail.is_empty() {
        let mut out = spread(&js);
        out.insert(head.clone(), replacement);
        return Ok(Value::Object(out));
    }
    let below = js.get(head)?;
    Ok(match below.json() {
        Some(inner) if is_record(&below) => {
            let inner = with_list(inner, tail, replacement)?;
            let mut out = spread(&js);
            out.insert(head.clone(), inner);
            Value::Object(out)
        }
        _ => data.clone(),
    })
}

/// `{ ...data, ...counts }`.
fn with_counts(data: &Value, counts: [(&str, Value); 3]) -> Value {
    let mut out = spread(&Js::of(data));
    for (key, value) in counts {
        out.insert(key.into(), value);
    }
    Value::Object(out)
}

/// `array.slice(start, end)`.
fn slice(items: &[Value], start: &Js<'_>, end: Option<&Js<'_>>) -> Vec<Value> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a list's length is far below 2^53"
    )]
    let n = items.len() as f64;
    let relative = |v: &Js<'_>| {
        let x = v.to_number();
        let x = if x.is_nan() { 0.0 } else { x.trunc() };
        if x < 0.0 { (n + x).max(0.0) } else { x.min(n) }
    };
    let from = relative(start);
    let to = end.map_or(n, relative);
    if from >= to {
        return Vec::new();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "within 0..=len"
    )]
    let (from, to) = (from as usize, to as usize);
    items[from..to].to_vec()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a list's length is far below 2^53"
)]
fn count(n: usize) -> f64 {
    n as f64
}

/// Port of `narrowAnswer` (`apps/desktop/src/main/mcpHost/narrow.ts:406`).
pub fn narrow_answer(data: Value, list: Option<String>, narrowing: Value) -> Result<Value, String> {
    let narrowing = Js::of(&narrowing);
    let mut working = data;
    let mut counts: Option<[(&str, Value); 3]> = None;
    if let Some(list) = &list {
        match list_in(&working, list)? {
            None => {
                counts = Some([
                    ("total", json!(0)),
                    ("returned", json!(0)),
                    ("nextOffset", Value::Null),
                ]);
            }
            Some(elements) => {
                let conditions = or_value(narrowing.get("where")?, json!([]));
                let mut kept = Vec::new();
                for element in elements {
                    let mut all = true;
                    for condition in conditions.array_for("every", "conditions")? {
                        if !condition_holds(&element, &Js::of(condition))?.unwrap_or(false) {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        kept.push(element);
                    }
                }
                let sort = narrowing.get("sort")?;
                if !sort.is_undefined() {
                    kept = sort_list(kept, &sort)?;
                }
                let offset = or_value(narrowing.get("offset")?, json!(0));
                let limit = narrowing.get("limit")?;
                let end = (!limit.is_undefined()).then(|| Js::owned(js_add(&offset, &limit)));
                let page = slice(&kept, &offset, end.as_ref());
                let next = Js::owned(js_add(&offset, &Js::owned(json!(page.len()))));
                let total = Js::owned(json!(kept.len()));
                let next_offset = if lt(&next, &total) {
                    next.to_value()
                } else {
                    Value::Null
                };
                let returned = page.len();
                working = with_list(
                    &working,
                    &wire_segments(&Js::owned(json!(list)))?,
                    Value::Array(page),
                )?;
                counts = Some([
                    ("total", json!(kept.len())),
                    ("returned", json!(returned)),
                    ("nextOffset", next_offset),
                ]);
            }
        }
    }

    let mut unknown_fields = Vec::new();
    let fields = narrowing.get("fields")?;
    if !fields.is_undefined() {
        let (selected, unknown) = select_fields(&working, &fields)?;
        working = selected;
        unknown_fields = unknown;
    }

    let mut parts = Vec::new();
    match (&list, &counts) {
        (Some(list), Some(counts)) => {
            let total = locale_number(counts[0].1.as_f64().unwrap_or(0.0));
            let returned = locale_number(counts[1].1.as_f64().unwrap_or(0.0));
            let next = Js::of(&counts[2].1);
            let more = if next.is_null() {
                ", and there are no more.".to_owned()
            } else {
                format!("; the next page starts at offset {}.", t(&next))
            };
            parts.push(format!(
                "{total} {} matched; {returned} returned{more}",
                noun(list)?
            ));
        }
        _ => {
            let one = !fields.is_nullish() && is_n(&fields.get("length")?, 1.0);
            parts.push(format!(
                "Narrowed to {} asked for.",
                if one { "the field" } else { "the fields" }
            ));
        }
    }
    if !unknown_fields.is_empty() {
        let named: Vec<String> = unknown_fields.iter().map(|p| format!("`{p}`")).collect();
        let it = if unknown_fields.len() == 1 {
            "it was"
        } else {
            "they were"
        };
        parts.push(format!(
            "Nothing is at {}, so {it} left out.",
            named.join(", ")
        ));
    }
    let data = match counts {
        Some(counts) => with_counts(&working, counts),
        None => working,
    };
    render_answer(&parts.join(" "), data)
}

fn size_of(text: &str, data: &Js<'_>) -> R<f64> {
    Ok(utf16_len(text) + json_len(data)?)
}

/// Port of `answerSize` (`apps/desktop/src/main/mcpHost/narrow.ts:448`).
pub fn answer_size(text: String, data: Value) -> Result<f64, String> {
    size_of(&text, &Js::of(&data))
}

fn answer_size_of(answer: &Value) -> R<f64> {
    size_of(
        answer["text"].as_str().unwrap_or(""),
        &Js::of(&answer["data"]),
    )
}

/// Port of `withinBudget` (`apps/desktop/src/main/mcpHost/narrow.ts:467`).
pub fn within_budget(
    text: String,
    data: Value,
    list: Option<String>,
    tool: String,
) -> Result<Option<Value>, String> {
    let size = size_of(&text, &Js::of(&data))?;
    if size <= ANSWER_BUDGET {
        return Ok(None);
    }
    if let Some(list) = &list
        && let Some(elements) = list_in(&data, list)?
    {
        return first_page(&data, list, &elements, size, &tool).map(Some);
    }
    partial_answer(&data, size, &tool).map(Some)
}

fn over_budget(size: f64) -> String {
    format!(
        "This answer would be {} characters, over EO's {}-character budget for one answer",
        locale_number(size),
        locale_number(ANSWER_BUDGET)
    )
}

fn first_page(data: &Value, list: &str, elements: &[Value], size: f64, tool: &str) -> R<Value> {
    let name = noun(list)?;
    let segments = wire_segments(&Js::owned(json!(list)))?;
    let first = elements.iter().find(|e| is_record(&Js::of(e)));
    let field = first
        .and_then(Value::as_object)
        .and_then(|o| o.keys().next().cloned())
        .unwrap_or_else(|| "id".into());
    let example = format!("{}.{field}", segments.join("."));
    let total = elements.len();
    let build = |n: usize| -> R<Value> {
        let next = (n < total).then_some(n);
        let summary = format!(
            "{}, so this is the first page: {} of {} {name}. Narrow it with `where` to filter the {name}, `fields` to keep only the paths you need (such as \"{example}\"), and `limit` with `offset` to page{} The eo_orient guide (eo_guide) describes all five; {tool} takes them.",
            over_budget(size),
            locale_number(count(n)),
            locale_number(count(total)),
            next.map_or_else(
                || ".".to_owned(),
                |next| format!(" — the next page starts at offset {next}.")
            ),
        );
        let page = with_list(data, &segments, Value::Array(elements[..n].to_vec()))?;
        let counts = [
            ("total", json!(total)),
            ("returned", json!(n)),
            ("nextOffset", next.map_or(Value::Null, Value::from)),
        ];
        render_answer(&summary, with_counts(&page, counts))
    };
    // The largest page that fits, found by halving.
    let mut low = 0;
    let mut high = total.min(1000);
    while low < high {
        let mid = (low + high).div_ceil(2);
        let probe = build(mid)?;
        if answer_size_of(&probe)? <= ANSWER_BUDGET {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    build(low)
}

/// One part `fit` left out: its path, its size and, for a list, its length.
struct Omitted {
    path: String,
    characters: f64,
    entries: Option<usize>,
}

/// As much of an answer as fits in `room` characters of JSON, in order, and what was left out.
fn fit(
    value: &Js<'_>,
    room: f64,
    prefix: &str,
    omitted: &mut Vec<Omitted>,
) -> R<(Map<String, Value>, f64)> {
    let mut kept = Map::new();
    let mut used = 2.0;
    for (key, held) in entries(value)? {
        let key_cost = json_len(&Js::owned(json!(key)))? + 2.0;
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        let cost = key_cost
            + if held.is_undefined() {
                0.0
            } else {
                json_len(&held)?
            };
        if used + cost <= room {
            kept.insert(key, held.to_value());
            used += cost;
            continue;
        }
        if is_record(&held) && used + key_cost + 2.0 <= room {
            let (inner, inner_used) = fit(&held, room - used - key_cost, &path, omitted)?;
            kept.insert(key, Value::Object(inner));
            used += key_cost + inner_used;
            continue;
        }
        let entries = match held.kind() {
            Kind::Array(items) => Some(items.len()),
            _ => None,
        };
        omitted.push(Omitted {
            path,
            characters: cost - key_cost,
            entries,
        });
    }
    Ok((kept, used))
}

fn partial_answer(data: &Value, size: f64, tool: &str) -> R<Value> {
    let build = |room: f64| -> R<Value> {
        let mut omitted = Vec::new();
        let (mut kept, _) = fit(&Js::of(data), room, "", &mut omitted)?;
        let named: Vec<String> = omitted
            .iter()
            .take(10)
            .map(|entry| {
                let entries = entry
                    .entries
                    .map_or_else(String::new, |n| format!(", {n} entries"));
                format!(
                    "`{}` ({} characters{entries})",
                    entry.path,
                    locale_number(entry.characters)
                )
            })
            .collect();
        let more = if omitted.len() > 10 {
            format!(" and {} more listed under omitted", omitted.len() - 10)
        } else {
            String::new()
        };
        let example = omitted.first().map_or("a.b", |entry| entry.path.as_str());
        let summary = format!(
            "{}, so this is the part that fits. Left out: {}{more}. Ask {tool} again with `fields` naming only the paths you need, such as \"{example}.<field>\".",
            over_budget(size),
            named.join(", "),
        );
        let listed: Vec<Value> = omitted
            .iter()
            .map(|entry| {
                let mut row =
                    json!({ "path": entry.path, "characters": number_value(entry.characters) });
                if let (Some(n), Some(row)) = (entry.entries, row.as_object_mut()) {
                    row.insert("entries".into(), json!(n));
                }
                row
            })
            .collect();
        kept.insert("omitted".into(), Value::Array(listed));
        render_answer(&summary, Value::Object(kept))
    };
    let mut room = (ANSWER_BUDGET / 2.0).floor() - 1000.0;
    let mut answer = build(room)?;
    while answer_size_of(&answer)? > ANSWER_BUDGET && room > 0.0 {
        room -= 2000.0;
        answer = build(room.max(0.0))?;
    }
    Ok(answer)
}

// ── render.ts ───────────────────────────────────────────────────────

// recorded-literal: the constant FROM_ENVIRONMENT_VARIABLES from @eo/core
const FROM_ENVIRONMENT_VARIABLES: &str = "From environment variables";
// recorded-literal: the constant UNREADABLE_SERVER_SECRET_LINE from @eo/core
const UNREADABLE_SERVER_SECRET_LINE: &str = "Stored, but this machine cannot read it";
// recorded-literal: the constant WEBHOOK_UNATTENDED_CARD_KIND from @eo/core
const WEBHOOK_UNATTENDED_CARD_KIND: &str = "pipelineWebhookUnattended";
// recorded-literal: the constant WEBHOOK_UNATTENDED_LABEL from @eo/core
const WEBHOOK_UNATTENDED_LABEL: &str = "Send webhook items on without a person reading them";
// recorded-literal: the constant REVIEWERS_FROM_REPOSITORY from @eo/core
const REVIEWERS_FROM_REPOSITORY: &str = "repository";
// recorded-literal: the constant WEBHOOK_PATH_PREFIX from @eo/core
const WEBHOOK_PATH_PREFIX: &str = "/webhooks/";

/// Port of `renderProjects` (`apps/desktop/src/main/mcpHost/render.ts:85`).
pub fn render_projects(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("projects")?, |project| {
        let active = if project.get("id")?.strict_eq(&data.get("activeProjectId")?) {
            " — **the project the window is showing**"
        } else {
            ""
        };
        let archived = if null(project, "archivedAt")? {
            ""
        } else {
            " — archived: nothing on it is dispatched until project_restore brings it back"
        };
        Ok(format!(
            "- {} (id: {}, key prefix: {}){active}{archived}",
            s(project, "name")?,
            s(project, "id")?,
            s(project, "keyPrefix")?
        ))
    })?;
    Ok(list(
        lines,
        "No projects yet. EO needs one before there is any work to look at.",
    ))
}

/// `value.length === 0 ? "none" : value.join(", ")`.
fn none_or_joined(v: &Js<'_>) -> R<String> {
    if empty(v)? {
        Ok("none".into())
    } else {
        join(v, ", ")
    }
}

/// One repository, in the terms someone deciding about it needs.
fn repository_line(repository: &Js<'_>) -> R<String> {
    let jira = repository.get("jira")?;
    let key = jira.get("projectKey")?;
    let jira_key = if key.is_null() {
        String::new()
    } else {
        format!("; Jira {}", t(&key))
    };
    let commands = format!(
        "test: {}; lint: {}; build: {}; each check killed after {} min\n  default pull request reviewers: {}\n  extra writable paths for sandboxed agents: {}",
        or(&repository.get("testCommand")?, "none"),
        or(&repository.get("lintCommand")?, "none"),
        or(&repository.get("buildCommand")?, "none"),
        s(repository, "checkTimeoutMinutes")?,
        none_or_joined(&repository.get("forge")?.get("reviewers")?)?,
        none_or_joined(&repository.get("extraWritablePaths")?)?,
    );
    let described = repository.get("description")?;
    let description = if described.is_null() || trim(&described)?.is_empty() {
        String::new()
    } else {
        format!("\n  {}", t(&described))
    };
    Ok(format!(
        "{} (id: {}, base branch {}{jira_key}){description}\n  {} — {} ticket(s)\n  {commands}{}",
        s(repository, "name")?,
        s(repository, "id")?,
        s(repository, "baseBranch")?,
        s(repository, "repoPath")?,
        s(repository, "itemCount")?,
        jira_settings(&repository.get("jira")?)?,
    ))
}

/// How a repository is wired to Jira, for one that is.
fn jira_settings(jira: &Js<'_>) -> R<String> {
    if null(jira, "connectionId")? {
        return Ok(String::new());
    }
    let fields = or_value(jira.get("fields")?, json!({}));
    let fields = entries(&fields)?;
    let statuses = or_value(jira.get("statusMap")?, json!({}));
    let statuses = entries(&statuses)?;
    let yes_no = |key: &str| -> R<&str> { Ok(if yes(jira, key)? { "yes" } else { "no" }) };
    let extra = if fields.is_empty() {
        "none".to_owned()
    } else {
        fields
            .iter()
            .map(|(id, value)| Ok(format!("{id}={}", json_text(value)?)))
            .collect::<R<Vec<_>>>()?
            .join(", ")
    };
    let status_map = if statuses.is_empty() {
        "empty — moving an item moves nothing in Jira".to_owned()
    } else {
        statuses
            .iter()
            .map(|(step, status)| format!("{step} → {}", t(status)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut lines = vec![
        format!(
            "Jira: {} on {} (connection {}) — token stored: {}",
            or(&jira.get("projectKey")?, "no project key"),
            or(&jira.get("baseUrl")?, "a connection EO no longer has"),
            s(jira, "connectionId")?,
            yes_no("credentialsConfigured")?
        ),
        format!(
            "issue types: {} for features, {} for stories; a new ticket creates an issue by default: {}",
            or(&jira.get("featureIssueType")?, "Epic"),
            or(&jira.get("storyIssueType")?, "Story"),
            yes_no("createByDefault")?
        ),
        format!("extra fields sent on create: {extra}"),
        format!("status map: {status_map}"),
    ];
    let transitions = or_value(jira.get("transitionFields")?, json!({}));
    for (status, transition) in entries(&transitions)? {
        let values = transition.get("values")?;
        let required = map(&transition.get("requires")?, |field| {
            let id = t(&field.get("id")?);
            let set = if values.get(&id)?.is_undefined() {
                "**not set**"
            } else {
                "set"
            };
            Ok(format!("{} ({id}: {set})", s(field, "name")?))
        })?;
        let needs = if required.is_empty() {
            "nothing beyond what EO already sends".to_owned()
        } else {
            required.join(", ")
        };
        lines.push(format!("moving to \"{status}\" needs {needs}"));
    }
    Ok(format!(
        "\n{}",
        lines
            .iter()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

/// Port of `renderRepositories` (`apps/desktop/src/main/mcpHost/render.ts:166`).
pub fn render_repositories(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("repositories")?, |r| {
        Ok(format!("- {}", repository_line(r)?))
    })?;
    Ok(list(lines, "No repositories are attached yet."))
}

/// Who acts on a step, in words.
fn owner_phrase(step: &Js<'_>) -> R<String> {
    let kind = step.get("type")?;
    if kind.is_str("user") {
        return Ok("waits for the person".into());
    }
    let action = or(&step.get("entryAction")?, "nothing");
    if kind.is_str("builtin") {
        return Ok(format!("EO runs `{action}`"));
    }
    Ok(format!(
        "`{}` runs `{action}`",
        or(&step.get("ownerRole")?, "nobody")
    ))
}

fn result_phrase(result: &Js<'_>) -> R<String> {
    let label = result.get("label")?;
    let label = if label.is_null() || label.is_str("") {
        String::new()
    } else {
        format!(" ({})", t(&label))
    };
    let target = s(result, "target")?;
    let name = result.get("targetName")?;
    let target = if name.is_null() {
        format!("`{target}`")
    } else {
        format!("**{}** (`{target}`)", t(&name))
    };
    Ok(format!("`{}`{label} → {target}", s(result, "resultKey")?))
}

/// Where an inherited Reference came from; nothing for the item's own.
fn reference_source(reference: &Js<'_>) -> R<String> {
    let from = reference.get("inheritedFrom")?;
    Ok(if from.is_null() {
        String::new()
    } else {
        format!(" (inherited from {})", t(&from))
    })
}

/// Who a pull request for this item asks to review it, and where that list came from.
fn reviewers_phrase(reviewers: &Js<'_>) -> R<Option<String>> {
    if reviewers.is_nullish() {
        return Ok(None);
    }
    let value = reviewers.destructure("value")?;
    let from = reviewers.destructure("inheritedFrom")?;
    if empty(&value)? && from.is_str(REVIEWERS_FROM_REPOSITORY) {
        return Ok(None);
    }
    let who = if empty(&value)? {
        "nobody".to_owned()
    } else {
        join(&value, ", ")?
    };
    Ok(Some(if from.is_null() {
        format!("{who} (set here)")
    } else if from.is_str(REVIEWERS_FROM_REPOSITORY) {
        format!("{who} (the repository's default)")
    } else {
        format!("{who} (inherited from {})", t(&from))
    }))
}

/// `const { branch, pullRequest, baseBranch, namedBranch } = item.git`.
fn git_of<'a>(item: &'a Js<'_>) -> R<[Js<'a>; 4]> {
    let git = item.get("git")?;
    let take = |key: &str| -> R<Js<'a>> { Ok(Js::owned(git.destructure(key)?.to_value())) };
    Ok([
        take("branch")?,
        take("pullRequest")?,
        take("baseBranch")?,
        take("namedBranch")?,
    ])
}

fn render_view_item(item: &Js<'_>) -> R<Vec<String>> {
    let mut lines = vec![
        format!(
            "They are looking at a ticket: **{}** ({}) — {}",
            s(item, "key")?,
            s(item, "type")?,
            s(item, "title")?
        ),
        String::new(),
        format!("- Its id, which is what a tool takes: `{}`", s(item, "id")?),
    ];
    let step = item.get("step")?;
    if step.truthy() {
        let terminal = if yes(&step, "isTerminal")? {
            ", terminal"
        } else {
            ""
        };
        lines.push(format!(
            "- On step **{}** (`{}`) — {}{terminal}",
            s(&step, "name")?,
            s(&step, "id")?,
            owner_phrase(&step)?
        ));
        let results = step.get("results")?;
        lines.push(if empty(&results)? {
            "- That step declares no results, so nothing routes out of it.".to_owned()
        } else {
            format!(
                "- That step declares: {}",
                map(&results, result_phrase)?.join("; ")
            )
        });
    } else {
        lines.push("- It is on no step — a feature is a container for stories rather than work of its own.".into());
    }
    let dependencies = item.get("dependencies")?;
    lines.push(if empty(&dependencies)? {
        "- It depends on nothing.".to_owned()
    } else {
        let deps = map(&dependencies, |dep| {
            Ok(format!("**{}** ({})", s(dep, "key")?, s(dep, "title")?))
        })?;
        format!("- It depends on {}", deps.join(", "))
    });
    let [branch, pull_request, base_branch, named_branch] = git_of(item)?;
    let shown = if branch.is_null() {
        "none yet".to_owned()
    } else {
        format!("`{}`", t(&branch))
    };
    let named = if !branch.is_null() && named_branch.truthy() {
        ", an existing branch named on this ticket — EO never rebases or force-pushes it"
    } else {
        ""
    };
    lines.push(format!("- Branch: {shown}{named}"));
    if !base_branch.is_null() {
        lines.push(format!(
            "- Base branch: `{}`, set on this ticket — its branch is cut from it and its pull request opens against it",
            t(&base_branch)
        ));
    }
    let pr = if pull_request.is_null() {
        "none opened".to_owned()
    } else {
        t(&pull_request)
    };
    lines.push(format!("- Pull request: {pr}"));
    let reference = item.get("reference")?;
    if !reference.is_null() {
        lines.push(format!(
            "- Reference: `{}`{}",
            s(&reference, "value")?,
            reference_source(&reference)?
        ));
    }
    if let Some(reviewers) = reviewers_phrase(&item.get("reviewers")?)? {
        lines.push(format!("- Pull request reviewers: {reviewers}"));
    }
    lines.push(String::new());
    lines.push(format!(
        "\"this ticket\", \"it\" and \"here\" mean **{}** unless they name something else.",
        s(item, "key")?
    ));
    Ok(lines)
}

fn render_view_pipeline(pipeline: &Js<'_>) -> R<Vec<String>> {
    let mut lines = vec![
        format!(
            "They are looking at a pipeline: **{}** (`{}`).",
            s(pipeline, "name")?,
            s(pipeline, "id")?
        ),
        String::new(),
    ];
    let steps = pipeline.get("steps")?;
    if empty(&steps)? {
        lines.push("It has no steps.".into());
        return Ok(lines);
    }
    lines.push("Its steps, in display order, and what each is holding right now:".into());
    lines.push(String::new());
    let steps = iterate(&steps)?;
    let mut sorted: Vec<&Value> = Vec::new();
    let owned: Vec<Value> = steps.iter().map(Js::to_value).collect();
    sorted.extend(owned.iter());
    eo_js::sort_by_number_field(&mut sorted, "position")?;
    for step in sorted {
        let step = Js::of(step);
        let holding_n = step.get("holding")?;
        let running = step.get("running")?;
        let holding = if is_n(&holding_n, 0.0) {
            "nothing here now".to_owned()
        } else {
            let worked = if is_n(&running, 0.0) {
                String::new()
            } else {
                format!(", {} being worked", t(&running))
            };
            format!(
                "{} ticket{} here now{worked}",
                t(&holding_n),
                one(&holding_n, "", "s")
            )
        };
        let checking = step.get("keepsChecking")?;
        let checking = if checking.is_null() {
            String::new()
        } else {
            format!(" · {}", text(&checking, "toLowerCase")?.to_lowercase())
        };
        lines.push(format!(
            "- `{}` **{}** — {}, {holding}{checking}",
            s(&step, "id")?,
            s(&step, "name")?,
            owner_phrase(&step)?
        ));
    }
    let paused = pipeline.get("paused")?;
    if gt_n(&paused, 0.0) {
        lines.push(String::new());
        lines.push(format!(
            "Beside the columns, a rail holds **{}** card{} that {} not in any of them — work parked by hand, or an agent's question waiting on an answer. {} not counted above.",
            t(&paused),
            one(&paused, "", "s"),
            one(&paused, "is", "are"),
            one(&paused, "It is", "They are")
        ));
    }
    let routes = pipeline.get("routes")?;
    lines.push(String::new());
    lines.push(if empty(&routes)? {
        "It declares no routes.".into()
    } else {
        "Its routes — what leaves each step, and where it goes:".into()
    });
    lines.push(String::new());
    for route in iterate(&routes)? {
        let name = route.get("fromStepName")?;
        let id = s(&route, "fromStepId")?;
        let from = if name.is_null() {
            format!("`{id}`")
        } else {
            format!("**{}** (`{id}`)", t(&name))
        };
        lines.push(format!("- {from} / {}", result_phrase(&route)?));
    }
    Ok(lines)
}

/// The rows a filter matched, in the screen's own order.
fn render_matching(matching: &Js<'_>) -> R<Vec<String>> {
    if matching.is_null() {
        return Ok(Vec::new());
    }
    let rows = matching.get("rows")?;
    let shown = rows.get("length")?;
    let total = matching.get("count")?;
    let capped = gt(&total, &shown);
    let ordered = yes(matching, "ordered")?;
    let order = if ordered {
        " in the order the screen shows them"
    } else {
        " — EO could not reproduce this screen's ordering, so these are matches in no particular order"
    };
    let more = if capped {
        format!(
            " The first {} are listed{order}; there are {} in all.",
            t(&shown),
            t(&total)
        )
    } else if ordered {
        String::new()
    } else {
        format!(" Listed{order}.")
    };
    let of = matching.get("of")?;
    let noun = if of.is_str("items") {
        "this project's tickets"
    } else if of.is_str("agents") {
        "the agents this installation has"
    } else if of.is_str("inbox") {
        "everything waiting on a person"
    } else {
        "undefined"
    };
    let mut lines = vec![
        format!(
            "EO matched the filter below against {noun}: **{}** row{}.{more}",
            t(&total),
            one(&total, "", "s")
        ),
        String::new(),
    ];
    if is_n(&shown, 0.0) {
        lines.push("Nothing matches it.".into());
    } else {
        lines.extend(map(&rows, |row| {
            let facts = map(&row.get("facts")?, |fact| {
                Ok(format!("{}: {}", s(fact, "label")?, s(fact, "value")?))
            })?;
            Ok(format!(
                "- **{}** — {} — id `{}`",
                s(row, "name")?,
                facts.join("; "),
                s(row, "id")?
            ))
        })?);
    }
    Ok(lines)
}

/// Port of `renderCurrentView` (`apps/desktop/src/main/mcpHost/render.ts:345`).
pub fn render_current_view(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if null(&data, "view")? {
        return Ok([
            format!(
                "There is no view to describe: {}",
                or(&data.get("absence")?, "nothing has been published.")
            ),
            String::new(),
            "This is an answer, not a failure. Do not guess at a screen — ask which ticket or pipeline is meant, or work from the conversation alone.".into(),
        ]
        .join("\n"));
    }
    let view = data.destructure("view")?;
    let mut lines: Vec<String> = vec![
        "# The screen right now".into(),
        String::new(),
        format!(
            "Read live from `{}` at the moment you called this. If the person navigates, call it again — this answer does not update itself.",
            s(&view, "route")?
        ),
        String::new(),
        "## What EO resolved".into(),
        String::new(),
    ];
    let showing = view.get("showing")?;
    let kind = showing.get("kind")?;
    let parameters = view.get("parameters")?;
    if kind.is_str("item") {
        lines.extend(render_view_item(&showing.get("item")?)?);
    } else if kind.is_str("proposedItem") {
        lines.extend(render_view_proposed_item(&showing.get("proposed")?)?);
    } else if kind.is_str("pipelineChanges") {
        lines.extend(render_view_pipeline_changes(&showing.get("changes")?)?);
    } else if kind.is_str("pipeline") {
        lines.extend(render_view_pipeline(&showing.get("pipeline")?)?);
        let filter = parameters.get("filter")?;
        let typed = if filter.is_nullish() {
            Js::UNDEFINED
        } else {
            filter.get("text")?
        };
        let typed = or_value(typed, json!(""));
        if !trim(&typed)?.is_empty() {
            lines.push(String::new());
            lines.push("**The board is narrowed by the search below**, and the counts above are of the cards it is showing — not of everything on this pipeline. Anything you are asked to do to \"these\" means those cards.".into());
        }
    } else {
        let screen = showing.get("screen")?;
        lines.push(format!(
            "They are on **{}** — {}",
            s(&screen, "name")?,
            s(&screen, "describes")?
        ));
    }

    let matching = view.get("matching")?;
    if !matching.is_null() {
        lines.push(String::new());
        lines.extend(render_matching(&matching)?);
    } else if !null(&parameters, "filter")? && showing.get("kind")?.is_str("screen") {
        lines.push(String::new());
        lines.push("EO does not resolve the rows of this screen's list, so what is on it is not listed below. The filter itself is a view parameter and is reported as one.".into());
    }

    lines.extend(
        [
            "",
            "## The view's own parameters",
            "",
            "These are facts about the screen, not about the work.",
            "",
        ]
        .map(String::from),
    );
    let filter = parameters.destructure("filter")?;
    let selection = parameters.destructure("selection")?;
    let sort = parameters.destructure("sort")?;
    if filter.is_null() {
        lines.push("- Filter: this screen has none.".into());
    } else {
        let facets = filter.get("facets")?;
        let mut set = Vec::new();
        for (name, value) in entries(&facets)? {
            if !value.is_str("all") && !value.is_str("false") && !value.is_str("") {
                set.push(format!("{name}={}", t(&value)));
            }
        }
        let typed = filter.get("text")?;
        let typed = if trim(&typed)?.is_empty() {
            "(empty)".to_owned()
        } else {
            format!("\"{}\"", t(&typed))
        };
        lines.push(format!("- Filter text, as typed: {typed}"));
        lines.push(format!(
            "- Filters set: {}",
            if set.is_empty() {
                "none".to_owned()
            } else {
                set.join(", ")
            }
        ));
    }
    let selected = if empty(&selection)? {
        "nothing".to_owned()
    } else {
        map(&selection, |id| Ok(format!("`{}`", t(id))))?.join(", ")
    };
    lines.push(format!("- Selected: {selected}"));
    let ordered = if sort.is_null() {
        "the screen's own default".to_owned()
    } else {
        format!("`{}`", t(&sort))
    };
    lines.push(format!("- Ordered by: {ordered}"));

    lines.extend(["", "## Typed and not saved", ""].map(String::from));
    let edits = view.get("unsavedEdits")?;
    if empty(&edits)? {
        lines.push("Nothing has been reported as unsaved. That is not a guarantee that every field holds what is stored — a screen reports the edits it knows how to report, and never a credential. If a stored value matters, read it with the tool that owns it rather than assuming this.".into());
    } else {
        lines.push("**These are not stored values.** They are what the person has typed into a field and not saved, so nothing in EO holds them and reading one back as configuration would be wrong.".into());
        lines.push(String::new());
        lines.extend(map(&edits, |edit| {
            let value = edit.get("value")?;
            let value = if value.is_str("") {
                "(cleared)".to_owned()
            } else {
                t(&value)
            };
            Ok(format!("- {}: {value}", s(edit, "field")?))
        })?);
    }

    if !view.get("matching")?.is_null() || !null(&parameters, "filter")? {
        lines.push(String::new());
        lines.push("Before acting on a filtered set, say back which rows you are about to touch. Acting on a misread filter is worse than a sentence of confirmation.".into());
    }
    Ok(lines.join("\n"))
}

/// A proposed item, said as what it is: not filed, with no key and no id.
fn render_view_proposed_item(proposed: &Js<'_>) -> R<Vec<String>> {
    let state = proposed.get("state")?;
    let state = [
        ("open", "The proposal is waiting to be approved. Nothing has been created. To change this item, propose the work again with the change made: the person approves a proposal whole, and a new one replaces this."),
        ("applied", "The proposal was approved, so the work it describes has been created. This is what was proposed, not the item as it stands now."),
        ("refused", "The proposal was approved and could not be applied; the reason is in the conversation. Nothing was created from it."),
        ("superseded", "A newer proposal has replaced the one this is part of, so it can no longer be approved."),
        ("closed", "The conversation this proposal is in has been put away, so it can no longer be approved."),
    ]
    .iter()
    .find(|(key, _)| state.is_str(key))
    .map_or("", |(_, words)| words);
    let mut lines = vec![
        format!(
            "They have a **proposed, unfiled {}** open: **{}**.",
            s(proposed, "type")?,
            s(proposed, "title")?
        ),
        String::new(),
        format!(
            "It is not filed yet — it has no key and no id, and no tool can read or change it. It is item {} of {} in a proposal made in the assistant conversation.",
            s(proposed, "position")?,
            s(proposed, "proposedTogether")?
        ),
        String::new(),
    ];
    let container = proposed.get("container")?;
    if !container.is_null() {
        lines.push(format!("- Under: {}", t(&container)));
    }
    lines.push(format!(
        "- Would be created on: {}",
        or(
            &proposed.get("landsOn")?,
            "not decided — the project has no single pipeline for it to land on"
        )
    ));
    let waits = proposed.get("waitsOn")?;
    let waits = if empty(&waits)? {
        "nothing".to_owned()
    } else {
        join(&waits, "; ")?
    };
    lines.push(format!("- Waits on: {waits}"));
    let criteria = proposed.get("acceptanceCriteria")?;
    if empty(&criteria)? {
        lines.push("- Acceptance criteria: none".into());
    } else {
        lines.push("- Acceptance criteria:".into());
        lines.extend(map(&criteria, |c| Ok(format!("  - {}", t(c))))?);
    }
    lines.push(String::new());
    lines.push(state.to_owned());
    Ok(lines)
}

/// A pipeline's Changes view: which pipeline, which versions are compared, and what changed.
fn render_view_pipeline_changes(changes: &Js<'_>) -> R<Vec<String>> {
    let mut lines = vec![
        format!(
            "They are looking at the **Changes** view of a pipeline: **{}** (`{}`). It is a read-only diff; nothing on it changes the pipeline.",
            s(changes, "name")?,
            s(changes, "id")?
        ),
        String::new(),
    ];
    let by = |version: &Js<'_>| -> R<String> {
        let name = version.get("createdByName")?;
        let who = if name.is_null() {
            "saved by EO".to_owned()
        } else {
            format!("saved by {}", t(&name))
        };
        let at = version.get("createdAt")?;
        let when = if gt_n(&at, 0.0) {
            format!(", {}", date_iso(&at)?)
        } else {
            String::new()
        };
        Ok(format!("{who}{when}"))
    };
    let found = |diff: &Js<'_>| -> R<Vec<String>> {
        let steps = diff.get("steps")?;
        let mut out = if empty(&steps)? {
            vec!["- No step was added, removed or edited.".to_owned()]
        } else {
            map(&steps, |step| {
                Ok(format!(
                    "- Step **{}**: {}",
                    s(step, "name")?,
                    s(step, "change")?
                ))
            })?
        };
        let routes = diff.get("routes")?;
        if empty(&routes)? {
            out.push("- No route changed.".into());
        } else {
            out.extend(map(&routes, |route| {
                Ok(format!(
                    "- Route **{}** / `{}`: {}",
                    s(route, "fromStepName")?,
                    s(route, "resultKey")?,
                    s(route, "change")?
                ))
            })?);
        }
        Ok(out)
    };
    let local = changes.get("local")?;
    if !local.is_null() {
        lines.push(format!(
            "**This machine's own edits**, against {} — the organisation's version this copy was based on. They are published nowhere.",
            version_label(&local.get("basedOn")?)
        ));
        lines.push(String::new());
        lines.extend(found(&local)?);
        lines.push(String::new());
    }
    let versions = changes.get("versions")?;
    if !versions.is_null() {
        let from = versions.destructure("from")?;
        let to = versions.destructure("to")?;
        lines.push(format!(
            "Comparing **{}** ({}) with **{}** ({}):",
            version_label(&from.get("number")?),
            by(&from)?,
            version_label(&to.get("number")?),
            by(&to)?
        ));
        lines.push(String::new());
        lines.extend(found(&versions)?);
    }
    if null(changes, "local")? && null(changes, "versions")? {
        lines.push("There is nothing to compare: the pipeline has one version, or the edits this view was opened on are not there.".into());
    }
    Ok(lines)
}

/// Port of `renderItems` (`apps/desktop/src/main/mcpHost/render.ts:525`).
pub fn render_items(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("items")?, |item| {
        let mut marks = Vec::new();
        if yes(item, "needsAttention")? {
            marks.push("needs attention".to_owned());
        }
        if !null(item, "heldAt")? {
            marks.push("held".into());
        }
        let open = item.get("openDependencyCount")?;
        if gt_n(&open, 0.0) {
            marks.push(format!("waiting on {}", t(&open)));
        }
        let latest = item.get("latestRunStatus")?;
        if !latest.is_null() {
            marks.push(format!("last run {}", t(&latest)));
        }
        let suffix = if marks.is_empty() {
            String::new()
        } else {
            format!(" [{}]", marks.join("; "))
        };
        let assignee = item.get("assigneeName")?;
        let who = if assignee.is_null() {
            String::new()
        } else {
            format!(" — {}", t(&assignee))
        };
        Ok(format!(
            "- {} ({}, {}){who} — {}{suffix}",
            s(item, "key")?,
            s(item, "type")?,
            s(item, "stepName")?,
            s(item, "title")?
        ))
    })?;
    Ok(list(lines, "No tickets here."))
}

/// Whether an `item_get` call named any of the parameters that pick its sections.
fn names_sections(request: &Js<'_>) -> R<bool> {
    if request.is_undefined() {
        return Ok(false);
    }
    for key in [
        "include",
        "commentsLimit",
        "commentsSince",
        "pinnedOnly",
        "runsLimit",
    ] {
        if !request.destructure(key)?.is_undefined() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `- attachment ${id}: ${name} (${mimeType}, ${size} bytes)`.
fn attachment_line(file: &Js<'_>) -> R<String> {
    Ok(format!(
        "- attachment {}: {} ({}, {} bytes)",
        s(file, "id")?,
        s(file, "name")?,
        s(file, "mimeType")?,
        s(file, "size")?
    ))
}

/// Port of `renderItem` (`apps/desktop/src/main/mcpHost/render.ts:556`).
pub fn render_item(data: Value, request: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if data.is_null() {
        return Ok("No ticket with that id. Call tickets_list for the ones that exist.".into());
    }
    let request = Js::of(&request);
    let narrowed = names_sections(&request)?;
    let item = data.destructure("item")?;
    let runs = data.destructure("runs")?;
    let comments = data.destructure("comments")?;
    let depends_on = data.destructure("dependsOn")?;
    let transitions = data.destructure("transitions")?;
    let decision = data.destructure("decision")?;
    let mut lines: Vec<String> = Vec::new();
    let push =
        |lines: &mut Vec<String>, more: &[&str]| lines.extend(more.iter().map(|l| (*l).to_owned()));
    if !item.is_undefined() {
        lines.extend([
            format!("# {} — {}", s(&item, "key")?, s(&item, "title")?),
            String::new(),
            format!("- id: {}", s(&item, "id")?),
            format!("- type: {}", s(&item, "type")?),
            format!("- step: {}", s(&item, "stepName")?),
            format!("- priority: {}", s(&item, "priority")?),
        ]);
        if !null(&item, "repositoryName")? {
            lines.push(format!("- repository: {}", s(&item, "repositoryName")?));
        }
        let [branch, pull_request, base_branch, named_branch] = git_of(&item)?;
        if !branch.is_null() {
            let named = if named_branch.truthy() {
                " (an existing branch, named on this ticket)"
            } else {
                ""
            };
            lines.push(format!("- branch: {}{named}", t(&branch)));
        }
        if !base_branch.is_null() {
            lines.push(format!("- base branch: {}", t(&base_branch)));
        }
        if !pull_request.is_null() {
            lines.push(format!("- pull request: {}", t(&pull_request)));
        }
        let reference = item.get("reference")?;
        if !reference.is_null() {
            lines.push(format!(
                "- reference: {}{}",
                s(&reference, "value")?,
                reference_source(&reference)?
            ));
        }
        if let Some(reviewers) = reviewers_phrase(&item.get("reviewers")?)? {
            lines.push(format!("- pull request reviewers: {reviewers}"));
        }
        if !null(&item, "jiraKey")? {
            lines.push(format!("- Jira: {}", s(&item, "jiraKey")?));
        }
        let held = item.get("heldAt")?;
        if !held.is_null() {
            lines.push(format!(
                "- **held** since {} — the scheduler will not pick it up until it is resumed",
                stamp(&held)
            ));
        }
        if yes(&item, "needsAttention")? {
            lines.push("- **needs attention** — someone is waiting on a person".into());
        }
        let active = if runs.is_nullish() {
            None
        } else {
            runs.find("runs", |run| {
                let status = run.get("status")?;
                Ok(status.is_str("queued") || status.is_str("running"))
            })?
        };
        if let Some(active) = active.map(Js::of).filter(Js::truthy) {
            lines.push(format!(
                "- **a run is in progress** ({}, {}) — moving or deleting this ticket will refuse unless the run is cancelled",
                s(&active, "agentName")?,
                s(&active, "action")?
            ));
        }
        let body = item.get("body")?;
        if body.as_string().is_some() && !trim(&body)?.is_empty() {
            push(&mut lines, &["", "## Description", ""]);
            lines.push(t(&body));
        }
        let criteria = item.get("acceptanceCriteria")?;
        if gt_n(&criteria.get("length")?, 0.0) {
            push(&mut lines, &["", "## Acceptance criteria", ""]);
            lines.extend(map(&criteria, |c| Ok(format!("- {}", t(c))))?);
        }
        let files = or_value(item.get("attachments")?, json!([]));
        if gt_n(&files.get("length")?, 0.0) {
            push(&mut lines, &["", "## Files", ""]);
            lines.extend(map(&files, attachment_line)?);
        }
        if !null(&item, "parentKey")? {
            push(&mut lines, &["", "## Parent", ""]);
            let parent = format!(
                "{} — {}",
                s(&item, "parentKey")?,
                or(&item.get("parentTitle")?, "")
            );
            lines.push(parent.trim_end_matches(is_js_whitespace).to_owned());
        }
    }
    if !depends_on.is_undefined() && gt_n(&depends_on.get("length")?, 0.0) {
        push(&mut lines, &["", "## Waits for", ""]);
        lines.extend(map(&depends_on, |dep| {
            Ok(format!(
                "- {} ({}) — {}{}",
                s(dep, "key")?,
                s(dep, "stepName")?,
                s(dep, "title")?,
                wait_clause(dep)?
            ))
        })?);
    } else if narrowed && !depends_on.is_undefined() {
        push(
            &mut lines,
            &[
                "",
                "## Waits for",
                "",
                "Nothing — it waits on no other ticket.",
            ],
        );
    }

    if narrowed && !decision.is_undefined() {
        push(&mut lines, &["", "## Decision", ""]);
        if empty(&decision)? {
            lines.push("Nothing to decide here: the ticket is not on a step that waits on a person's decision.".into());
        } else {
            lines.extend(map(&decision, |result| {
                let target = result.get("targetName")?;
                let target = if target.is_null() {
                    String::new()
                } else {
                    format!(" → {}", t(&target))
                };
                Ok(format!(
                    "- {} ({}){target}",
                    s(result, "label")?,
                    s(result, "key")?
                ))
            })?);
            push(&mut lines, &["", "Decide with item_decide."]);
        }
    }

    if !runs.is_undefined() && gt_n(&runs.get("length")?, 0.0) {
        push(&mut lines, &["", "## Runs", ""]);
        for run in iterate(&runs)? {
            let cost = run.get("costCents")?;
            let cost = if cost.is_null() {
                String::new()
            } else {
                format!(", {}", money(&cost))
            };
            let ok = run.get("verificationOk")?;
            let unchecked = run.get("verificationNotChecked")?;
            let not_checked = if ok.is_null() || empty(&unchecked)? {
                String::new()
            } else {
                format!(" — not checked: {}", join(&unchecked, ", ")?)
            };
            let verdict = if ok.is_null() {
                String::new()
            } else {
                format!(
                    ", verification {}{not_checked}",
                    if ok.truthy() { "passed" } else { "failed" }
                )
            };
            lines.push(format!(
                "- {} — {} {}: {} (attempt {}{cost}{verdict})",
                s(&run, "id")?,
                s(&run, "agentName")?,
                s(&run, "action")?,
                s(&run, "status")?,
                s(&run, "attempt")?
            ));
            let error = run.get("error")?;
            if !error.is_null() {
                lines.push(format!("  - error: {}", t(&error)));
            }
        }
        push(&mut lines, &["", "Read one with run_events."]);
    } else if narrowed && !runs.is_undefined() {
        push(&mut lines, &["", "## Runs", "", "None."]);
    }

    if narrowed && !transitions.is_undefined() {
        push(&mut lines, &["", "## Transitions", ""]);
        if empty(&transitions)? {
            lines.push("None — it has not moved.".into());
        }
        for transition in iterate(&transitions)? {
            let reason = transition.get("reason")?;
            let reason = if reason.is_null() {
                String::new()
            } else {
                format!(" — {}", t(&reason))
            };
            lines.push(format!(
                "- {} {} → {}, by {}{reason}",
                stamp(&transition.get("ts")?),
                or(&transition.get("fromStepId")?, "(entered)"),
                s(&transition, "toStepId")?,
                s(&transition, "actor")?
            ));
        }
    }

    if !comments.is_undefined() && gt_n(&comments.get("length")?, 0.0) {
        push(&mut lines, &["", "## Thread", ""]);
        for comment in iterate(&comments)? {
            let role = comment.get("authorRole")?;
            let role = if role.is_null() {
                String::new()
            } else {
                format!(" ({})", t(&role))
            };
            let pin = if yes(&comment, "pinned")? {
                " [pinned]"
            } else {
                ""
            };
            let waiting = if yes(&comment, "awaitingHuman")? {
                " [waiting on you]"
            } else {
                ""
            };
            let indent = if null(&comment, "parentId")? {
                ""
            } else {
                "> "
            };
            lines.push(format!(
                "{indent}### {}{role} — {}{pin}{waiting} — {}",
                s(&comment, "authorName")?,
                s(&comment, "kind")?,
                stamp(&comment.get("createdAt")?)
            ));
            lines.push(indent.trim_end().to_owned());
            let body = comment.get("body")?;
            let body = if body.truthy() {
                body
            } else {
                Js::owned(json!("(attachment only)"))
            };
            lines.push(indented(&body, indent)?);
            lines.extend(offered_lines(&comment.get("options")?, indent)?);
            let files = or_value(comment.get("attachments")?, json!([]));
            for attachment in iterate(&files)? {
                lines.push(format!("{indent}{}", attachment_line(&attachment)?));
            }
            lines.push(indent.trim_end().to_owned());
        }
    } else if narrowed && !comments.is_undefined() {
        push(&mut lines, &["", "## Thread", "", "No comments match."]);
    }

    let start = lines
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(lines.len());
    Ok(lines[start..].join("\n"))
}

/// Port of `renderInbox` (`apps/desktop/src/main/mcpHost/render.ts:645`).
pub fn render_inbox(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let summary = data.get("summary")?;
    let header = if yes(&summary, "everythingBlocked")? {
        "**Every ticket that could be moving is waiting on a person.** The pipeline is idle."
            .to_owned()
    } else {
        format!(
            "{} open, {} blocking.",
            s(&summary, "openCount")?,
            s(&summary, "blockingCount")?
        )
    };
    let handled = map(&data.get("handledMessages")?, |message| {
        let at = message.get("handledAt")?;
        let at = if at.is_nullish() {
            message.get("createdAt")?
        } else {
            at
        };
        Ok(format!(
            "- {} — {} ({}). Message id {}.",
            first_line(&message.get("body")?)?,
            handled_words(message, "open")?,
            stamp(&at),
            s(message, "id")?
        ))
    })?;
    let recently = if handled.is_empty() {
        String::new()
    } else {
        format!("\n\n## Recently handled messages\n\n{}", handled.join("\n"))
    };
    let items = data.get("items")?;
    let messages = data.get("messages")?;
    if empty(&items)? && empty(&messages)? {
        return Ok(format!(
            "{header}\n\nNothing is waiting on anyone.{recently}"
        ));
    }
    let options_of = |row: &Js<'_>| -> R<String> {
        Ok(offered_lines(&row.get("options")?, "  ")?
            .iter()
            .map(|line| {
                if trim(&Js::owned(json!(line)))?.is_empty() {
                    Ok(String::new())
                } else {
                    Ok(format!("\n{line}"))
                }
            })
            .collect::<R<Vec<_>>>()?
            .concat())
    };
    let mut rows = map(&messages, |message| {
        let options = options_of(message)?;
        let first = first_line(&message.get("body")?)?;
        Ok(format!(
            "- MESSAGE from EO (no ticket; {}, {}): {first}{options}\n  {}",
            s(message, "source")?,
            stamp(&message.get("createdAt")?),
            message_handling(message)?
        ))
    })?;
    rows.extend(map(&items, |item| {
        let options = options_of(item)?;
        let first = first_line(&item.get("body")?)?;
        Ok(format!(
            "- {}{} — {}\n  {} ({}, {}): {first}{options}\n  Reply with comment_post using itemId {} and parentId {}.",
            if yes(item, "blocking")? { "**BLOCKING** " } else { "" },
            s(item, "itemKey")?,
            s(item, "itemTitle")?,
            s(item, "authorName")?,
            s(item, "kind")?,
            stamp(&item.get("createdAt")?),
            s(item, "itemId")?,
            s(item, "commentId")?
        ))
    })?);
    Ok(format!("{header}\n\n{}{recently}", rows.join("\n")))
}

/// `${messageHandledWords(message) ?? fallback}`.
fn handled_words(message: &Js<'_>, fallback: &str) -> R<String> {
    let words = messages::message_handled_words(message.to_value(), None)?;
    Ok(or(&Js::of(&words), fallback))
}

/// How an open message is answered or dismissed over MCP: never with comment_post.
fn message_handling(message: &Js<'_>) -> R<String> {
    let answers = comment_options::answer_options(Some(message.get("options")?.to_value()))?;
    let answers = Js::of(&answers);
    let id = s(message, "id")?;
    let none = empty(&answers)?;
    let answer = if none {
        String::new()
    } else {
        let quoted = map(&answers, json_text)?;
        format!(
            "Answer it with message_answer (messageId {id}, answer one of: {}), or ",
            quoted.join(", ")
        )
    };
    let dismiss = format!(
        "{} without answering with message_dismiss (messageId {id})",
        if none { "Close it" } else { "close it" }
    );
    Ok(format!(
        "{answer}{dismiss}. Not with comment_post. Message id {id}."
    ))
}

/// Port of `renderMessageHandled` (`apps/desktop/src/main/mcpHost/render.ts:699`).
pub fn render_message_handled(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let message = data.get("message")?;
    if message.is_null() {
        return Ok(raw_or(
            &data.get("problem")?,
            "That message was not handled.",
        ));
    }
    let first = first_line(&message.get("body")?)?;
    Ok(Value::from(format!(
        "{}: the message {} (\"{first}\").",
        handled_words(&message, "Still open")?,
        s(&message, "id")?
    )))
}

/// Port of `renderRunEvents` (`apps/desktop/src/main/mcpHost/render.ts:705`).
pub fn render_run_events(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let events = map(&data.get("events")?, |event| {
        Ok(format!(
            "[{}] {} {}: {}",
            s(event, "seq")?,
            stamp(&event.get("ts")?),
            s(event, "type")?,
            json_text(&event.get("payload")?)?
        ))
    })?;
    let next = data.get("nextSeq")?;
    let more = if next.is_null() {
        "\n\n(end of the log so far)".to_owned()
    } else {
        format!(
            "\n\n(more — call run_events again with fromSeq: {})",
            t(&next)
        )
    };
    Ok(format!(
        "{}{more}",
        list(events, "This run has recorded no events.")
    ))
}

/// A count of tokens, grouped by thousands.
fn tokens(count: &Js<'_>) -> R<String> {
    if count.is_null() {
        Ok("?".into())
    } else {
        to_locale(count)
    }
}

/// Port of `renderRuns` (`apps/desktop/src/main/mcpHost/render.ts:731`).
pub fn render_runs(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let runs = data.get("runs")?;
    if empty(&runs)? {
        return Ok("No runs match.".into());
    }
    let lines = map(&runs, |run| {
        let on = or(&run.get("itemKey")?, "no item");
        let backend = run.get("backend")?;
        let backend = if backend.is_null() {
            "EO itself".to_owned()
        } else {
            format!(
                "{}/{}",
                t(&backend),
                or(&run.get("model")?, "default model")
            )
        };
        let duration = run.get("durationMs")?;
        let took = if duration.is_null() {
            "not ended".to_owned()
        } else {
            format!("{} min", to_fixed(duration.to_number() / 60_000.0, 1))
        };
        let micro = run.get("costMicrocents")?;
        let cost = if micro.is_null() {
            "cost unknown".to_owned()
        } else {
            format!("${}", to_fixed(micro.to_number() / 100_000_000.0, 4))
        };
        let mut extras = Vec::new();
        let attempt = run.get("attempt")?;
        if !attempt.is_null() && gt_n(&attempt, 1.0) {
            extras.push(format!("attempt {}", t(&attempt)));
        }
        for (key, words) in [
            ("verdict", "verdict"),
            ("interruption", "interrupted by"),
            ("threadId", "thread"),
        ] {
            let value = run.get(key)?;
            if !value.is_null() {
                extras.push(format!("{words} {}", t(&value)));
            }
        }
        let delivered = run.get("memoryDelivered")?;
        let used = run.get("memoryUsed")?;
        if !delivered.is_null() && !used.is_null() {
            extras.push(format!(
                "memory {} delivered, {} used",
                t(&delivered),
                t(&used)
            ));
        }
        let extras = if extras.is_empty() {
            String::new()
        } else {
            format!(" · {}", extras.join(" · "))
        };
        Ok(format!(
            "- {on} {} · {backend} · {} · started {} · {took} · {} in / {} out · {cost}{extras}",
            s(run, "action")?,
            s(run, "status")?,
            stamp(&run.get("startedAt")?),
            tokens(&run.get("tokensIn")?)?,
            tokens(&run.get("tokensOut")?)?
        ))
    })?;
    Ok(format!(
        "{} run(s), newest first.\n\n{}",
        t(&runs.get("length")?),
        lines.join("\n")
    ))
}

/// One group's figures, or the whole set's, on one line.
fn run_totals_line(totals: &Js<'_>) -> R<String> {
    let elapsed = totals.get("elapsedMinutes")?;
    let elapsed = if elapsed.is_null() {
        "none ended".to_owned()
    } else {
        format!("{} min elapsed", t(&elapsed))
    };
    let reviews = totals.get("reviews")?;
    let reviews = if is_n(&reviews, 0.0) {
        String::new()
    } else {
        format!(
            " · {} of {} review(s) rejected",
            s(totals, "rejections")?,
            t(&reviews)
        )
    };
    Ok(format!(
        "{} run(s) · {} min active · {elapsed} · {} in / {} out · {}{reviews}",
        s(totals, "count")?,
        s(totals, "activeMinutes")?,
        tokens(&totals.get("tokensIn")?)?,
        tokens(&totals.get("tokensOut")?)?,
        money(&totals.get("costCents")?)
    ))
}

/// Port of `renderRunSummary` (`apps/desktop/src/main/mcpHost/render.ts:774`).
pub fn render_run_summary(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if is_n(&data.get("overall")?.get("count")?, 0.0) {
        return Ok("No runs match.".into());
    }
    let group_by = data.get("groupBy")?;
    let none = if group_by.is_str("day") {
        "not started"
    } else if group_by.is_str("backend") {
        "EO itself"
    } else {
        "no item"
    };
    let groups = map(&data.get("groups")?, |group| {
        Ok(format!(
            "- {}: {}",
            or(&group.get("key")?, none),
            run_totals_line(group)?
        ))
    })?;
    Ok(format!(
        "By {}. All of them: {}.\n\n{}",
        t(&group_by),
        run_totals_line(&data.get("overall")?)?,
        groups.join("\n")
    ))
}

/// One memory entry's facts on one line.
fn memory_entry_line(entry: &Js<'_>) -> R<String> {
    let scope = entry.get("scope")?;
    let name = scope.get("name")?;
    let scope = format!(
        "{} {}",
        s(&scope, "kind")?,
        if name.is_nullish() {
            s(&scope, "id")?
        } else {
            t(&name)
        }
    );
    let source = entry.get("source")?;
    let source = if source.get("type")?.is_str("person") {
        "a person".to_owned()
    } else {
        let key = source.get("itemKey")?;
        format!(
            "{}{}",
            if yes(entry, "extracted")? {
                "extracted from a run"
            } else {
                "a run's note"
            },
            if key.is_null() {
                String::new()
            } else {
                format!(" on {}", t(&key))
            }
        )
    };
    let state = entry.get("state")?;
    let state = if state.is_str("active") {
        "active".to_owned()
    } else {
        format!(
            "{} ({}) {}",
            t(&state),
            or(&entry.get("retiredReason")?, "retired"),
            stamp(&entry.get("retiredAt")?)
        )
    };
    let mut extras = Vec::new();
    if yes(entry, "contradictsRepositoryFile")? {
        extras.push("contradicts a repository file".to_owned());
    }
    let consolidation = entry.get("consolidationId")?;
    if !consolidation.is_null() {
        extras.push(format!("consolidation {}", t(&consolidation)));
    }
    let score = entry.get("score")?;
    if !score.is_undefined() {
        extras.push(format!("score {}", precision_of(&score)?));
    }
    let extras = if extras.is_empty() {
        String::new()
    } else {
        format!(" · {}", extras.join(" · "))
    };
    Ok(format!(
        "{} · {scope} · {source} · {state} · written {} · delivered to {} run(s), used by {}{extras}",
        s(entry, "id")?,
        stamp(&entry.get("createdAt")?),
        s(entry, "deliveries")?,
        s(entry, "uses")?
    ))
}

/// `- ${memoryEntryLine(entry)}\n  ${entry.body.replaceAll("\n", "\n  ")}`, per entry.
fn memory_entries(entries: &Js<'_>) -> R<Vec<String>> {
    map(entries, |entry| {
        Ok(format!(
            "- {}\n  {}",
            memory_entry_line(entry)?,
            body_indented(&entry.get("body")?)?
        ))
    })
}

/// `entr${n === 1 ? "y" : "ies"}`.
fn entries_word(n: &Js<'_>) -> &'static str {
    one(n, "y", "ies")
}

/// Port of `renderMemorySearch` (`apps/desktop/src/main/mcpHost/render.ts:802`).
pub fn render_memory_search(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let found = data.get("entries")?;
    // On an array, `data.entries` is `Array.prototype.entries`, a function of length 0.
    if matches!(data.kind(), Kind::Array(_)) || empty(&found)? {
        return Ok("No memory entries match.".into());
    }
    let ranked = found.some("entries", |entry| Ok(!entry.get("score")?.is_undefined()))?;
    let lines = memory_entries(&found)?;
    let n = found.get("length")?;
    Ok(format!(
        "{} entr{}, {}.\n\n{}",
        t(&n),
        entries_word(&n),
        if ranked {
            "best match first"
        } else {
            "newest first"
        },
        lines.join("\n")
    ))
}

/// A consolidation's figures on one line.
fn consolidation_line(c: &Js<'_>) -> R<String> {
    let finished = c.get("finishedAt")?;
    let ended = if finished.is_null() {
        "not finished".to_owned()
    } else {
        format!("finished {}", stamp(&finished))
    };
    let restored = if yes(c, "restored")? {
        format!(" · restored {}", stamp(&c.get("restoredAt")?))
    } else {
        String::new()
    };
    let note = c.get("note")?;
    let note = if note.is_null() {
        String::new()
    } else {
        format!(" — {}", t(&note))
    };
    Ok(format!(
        "{} · {} ({}) · started {} · {ended} · replaced {}, produced {}{restored}{note}",
        s(c, "id")?,
        s(c, "status")?,
        s(c, "trigger")?,
        stamp(&c.get("startedAt")?),
        s(c, "replacedCount")?,
        s(c, "producedCount")?
    ))
}

/// Port of `renderMemoryEntry` (`apps/desktop/src/main/mcpHost/render.ts:807`).
pub fn render_memory_entry(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    if !yes(&data, "ok")? {
        return Ok(raw(&data.get("problem")?));
    }
    let replaced = data.get("replaced")?;
    let replaced = if empty(&replaced)? {
        "It replaced no earlier version through an edit.".to_owned()
    } else {
        format!(
            "Earlier versions it replaced through edits, newest first:\n{}",
            memory_entries(&replaced)?.join("\n")
        )
    };
    let superseded = data.get("superseded")?;
    let superseded = if empty(&superseded)? {
        "It superseded no entry.".to_owned()
    } else {
        format!(
            "Entries it superseded as a note, as it named them:\n{}",
            memory_entries(&superseded)?.join("\n")
        )
    };
    let by = |key: &str, none: &str, some: &str| -> R<String> {
        let c = data.get(key)?;
        Ok(if c.is_null() {
            none.to_owned()
        } else {
            format!("{some} {}", consolidation_line(&c)?)
        })
    };
    let produced = by(
        "producedBy",
        "No consolidation wrote it.",
        "Written by consolidation",
    )?;
    let retired = by(
        "retiredBy",
        "No consolidation retired it.",
        "Retired by consolidation",
    )?;
    let entry = data.get("entry")?;
    Ok(Value::from(format!(
        "{}\n\n{}\n\n{replaced}\n\n{superseded}\n\n{produced}\n{retired}",
        memory_entry_line(&entry)?,
        s(&entry, "body")?
    )))
}

/// Port of `renderMemoryConsolidations` (`apps/desktop/src/main/mcpHost/render.ts:825`).
pub fn render_memory_consolidations(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("consolidations")?, |c| {
        Ok(format!("- {}", consolidation_line(c)?))
    })?;
    let listed = list(lines, "This scope has never been consolidated.");
    let pending = data.get("pending")?;
    Ok(if pending.is_null() {
        listed
    } else {
        format!(
            "A consolidation of this scope is {} now.\n\n{listed}",
            t(&pending)
        )
    })
}

/// Port of `renderMemoryConsolidateNow` (`apps/desktop/src/main/mcpHost/render.ts:833`).
pub fn render_memory_consolidate_now(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    if data.get("outcome")?.is_str("refused") {
        return Ok(raw(&data.get("message")?));
    }
    Ok(Value::from(format!(
        "{}\n\nmemory_consolidations_list shows it, and how it ended once it has.",
        s(&data, "message")?
    )))
}

/// Port of `renderMemoryConsolidationRestored` (`apps/desktop/src/main/mcpHost/render.ts:871`).
pub fn render_memory_consolidation_restored(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = memory_entries(&data.get("entries")?)?;
    let restored = data.get("restored")?;
    let retired = data.get("retired")?;
    let touched = if lines.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nThe entries it touched, as they now stand:\n{}",
            lines.join("\n")
        )
    };
    Ok(format!(
        "Restored the set from before consolidation {}: {} entr{} {} active again, and {} it produced {} retired.{touched}",
        s(&data.get("consolidation")?, "id")?,
        t(&restored),
        entries_word(&restored),
        one(&restored, "is", "are"),
        t(&retired),
        one(&retired, "is", "are")
    ))
}

/// Port of `renderEngineStatus` (`apps/desktop/src/main/mcpHost/render.ts:880`).
pub fn render_engine_status(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let count = s(&data, "activeRunCount")?;
    Ok(if yes(&data, "paused")? {
        format!(
            "Dispatch is **paused**. {count} run(s) still in flight. Nothing new will start until engine_resume, except the system agent's runs, which carry on while paused."
        )
    } else {
        format!("Dispatch is running. {count} run(s) in flight.")
    })
}

/// Port of `renderAgents` (`apps/desktop/src/main/mcpHost/render.ts:886`).
pub fn render_agents(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("agents")?, |agent| {
        let model = agent.get("model")?;
        let model = if model.is_null() {
            "provider default".to_owned()
        } else {
            t(&model)
        };
        let state = if !null(agent, "archivedAt")? {
            " — archived"
        } else if yes(agent, "enabled")? {
            ""
        } else {
            " — disabled"
        };
        Ok(format!(
            "- {} (id: {}, role {}, {}/{model}){state}",
            s(agent, "name")?,
            s(agent, "id")?,
            s(agent, "role")?,
            s(agent, "provider")?
        ))
    })?;
    Ok(list(lines, "No agents are configured."))
}

/// Port of `renderItemTypes` (`apps/desktop/src/main/mcpHost/render.ts:919`).
pub fn render_item_types(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("types")?, |kind| {
        let owner = if !kind.get("packSlug")?.is_str("local") {
            format!(
                "a {} pack's type — its label and plural can change and optional fields can be added beside the pack's own; the pack's fields and its container flag cannot change, and it cannot be deleted",
                s(kind, "packSlug")?
            )
        } else {
            "made here — its label, plural, fields and container flag can change, and it can be deleted while no item is of it".to_owned()
        };
        let mut fields = Vec::new();
        for field in spec_shape::spec_fields(kind.get("specShape")?.to_value())? {
            let field = Js::of(&field);
            let mut notes = vec![
                elem(&field.get("kind")?),
                if yes(&field, "required")? {
                    "required"
                } else {
                    "optional"
                }
                .to_owned(),
            ];
            let values = field.get("values")?;
            if !values.is_undefined() {
                notes.push(format!("one of {}", join(&values, ", ")?));
            }
            if yes(&field, "criteria")? {
                notes.push("holds the acceptance criteria".into());
            }
            if yes(&field, "added")? {
                notes.push("added in this project".into());
            }
            let description = field.get("description")?;
            let description = if description.is_undefined() {
                String::new()
            } else {
                format!(" — {}", t(&description))
            };
            fields.push(format!(
                "  - field `{}` ({}){description}",
                s(&field, "name")?,
                notes.join(", ")
            ));
        }
        let mut rows = vec![
            format!(
                "- {} / {} (id: {}, filed as `{}`, {}, {} item(s) of it)",
                s(kind, "label")?,
                s(kind, "plural")?,
                s(kind, "id")?,
                s(kind, "slug")?,
                if yes(kind, "container")? {
                    "holds other items"
                } else {
                    "is the work"
                },
                s(kind, "itemCount")?
            ),
            format!("  {owner}"),
        ];
        if fields.is_empty() {
            rows.push("  no fields: an item of it carries a title and a description only".into());
        } else {
            rows.extend(fields);
        }
        Ok(rows.join("\n"))
    })?;
    Ok(list(lines, "This project has no item types."))
}

/// `describeActionUse` (`apps/desktop/src/main/ipc/roleActionCommands.ts`).
fn describe_action_use(using: &Js<'_>) -> R<String> {
    let finishing = using.get("finishing")?;
    let step = s(using, "stepName")?;
    let pipeline = s(using, "pipelineName")?;
    if finishing.is_undefined() {
        return Ok(format!("\"{step}\" ({pipeline})"));
    }
    let version = finishing.destructure("version")?;
    let items = finishing.destructure("items")?;
    Ok(format!(
        "\"{step}\" ({pipeline} v{}, {} ticket{} still finishing on it)",
        t(&version),
        t(&items),
        one(&items, "", "s")
    ))
}

/// `[...roles.map((role) => ({ role: role.slug, actions: role.actions ?? [] })), ...(roleActions ?? [])]`.
fn role_catalog(data: &Js<'_>) -> R<Vec<(Value, Value)>> {
    let mut out = map(&data.get("roles")?, |role| {
        Ok((
            role.get("slug")?.to_value(),
            or_value(role.get("actions")?, json!([])).to_value(),
        ))
    })?;
    let own = or_value(data.get("roleActions")?, json!([]));
    for entry in iterate(&own)? {
        out.push((
            entry.destructure("role")?.to_value(),
            entry.destructure("actions")?.to_value(),
        ));
    }
    Ok(out)
}

/// Port of `renderRegistry` (`apps/desktop/src/main/mcpHost/render.ts:954`).
pub fn render_registry(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let reuse = |value: &Js<'_>| {
        if value.is_str("per-conversation") {
            "one thread per conversation"
        } else if value.truthy() {
            "one thread per ticket"
        } else {
            "a fresh thread per run"
        }
    };
    let settings = or_value(data.get("actionSettings")?, json!([]));
    let reviewed = |role: &Js<'_>, action: &Js<'_>, shipped: &Js<'_>| -> R<bool> {
        let found = settings.find("settings", |entry| {
            Ok(entry.get("role")?.strict_eq(role) && entry.get("action")?.strict_eq(action))
        })?;
        let setting = match found {
            Some(entry) => Js::of(entry).get("learningReview")?.to_value(),
            None => undefined_value(),
        };
        let setting = Js::of(&setting);
        Ok(if setting.is_nullish() {
            !matches!(shipped.kind(), Kind::Bool(false))
        } else {
            setting.truthy()
        })
    };
    let pairs = role_catalog(&data)?;
    let mut catalog = Vec::new();
    for (role, actions) in &pairs {
        let role = Js::of(role);
        for action in Js::of(actions).array_for("flatMap", "actions")? {
            let action = Js::of(action);
            let description = action.get("description")?;
            catalog.push(format!(
                "- {} / {} ({}){}",
                t(&role),
                s(&action, "action")?,
                if yes(&action, "packShipped")? {
                    "ships with the role, read-only"
                } else {
                    "defined by the role"
                },
                if description.is_str("") {
                    String::new()
                } else {
                    format!(" — {}", t(&description))
                }
            ));
            catalog.extend(map(&action.get("results")?, |result| {
                let meaning = result.get("meaning")?;
                let meaning = if meaning.is_undefined() || meaning.is_str("") {
                    String::new()
                } else {
                    format!(" — {}", t(&meaning))
                };
                Ok(format!(
                    "  - result `{}` ({}){meaning}",
                    s(result, "key")?,
                    s(result, "label")?
                ))
            })?);
            let fields = action.get("fields")?;
            if !fields.is_undefined() && !entries(&fields)?.is_empty() {
                catalog.push(format!("  - fields: {}", json_text(&fields)?));
            }
            if !reviewed(
                &role,
                &action.get("action")?,
                &action.get("learningReview")?,
            )? {
                catalog.push("  - learning review: off (its runs get no learning review)".into());
            }
            let used_by = or_value(action.get("usedBy")?, json!([]));
            catalog.push(if empty(&used_by)? {
                "  - used by no step".to_owned()
            } else {
                format!(
                    "  - used by {}",
                    map(&used_by, describe_action_use)?.join(", ")
                )
            });
        }
    }

    let mut listed = Vec::new();
    for (role, actions) in role_catalog(&data)? {
        let role = t(&Js::of(&role));
        for action in Js::of(&actions).array_for("flatMap", "actions")? {
            listed.push(format!("{role} {}", s(&Js::of(action), "action")?));
        }
    }
    let mut pack_actions: Vec<Value> = Vec::new();
    for role in data.get("roles")?.array_for("flatMap", "roles")? {
        let role = Js::of(role);
        let actions = or_value(role.get("actions")?, json!([]));
        pack_actions.extend(map(&actions, |action| {
            Ok(action.get("action")?.to_value())
        })?);
    }
    let is_pack = |entry: &Js<'_>| -> R<bool> {
        let action = entry.get("action")?;
        Ok(pack_actions
            .iter()
            .any(|a| same_value_zero(&Js::of(a), &action)))
    };
    let unlisted = keep(&settings, |entry| {
        let key = format!("{} {}", s(entry, "role")?, s(entry, "action")?);
        Ok(!listed.contains(&key))
    })?;
    let mut inherited = Vec::new();
    let mut other = Vec::new();
    for entry in &unlisted {
        if is_pack(&Js::of(entry))? {
            inherited.push(*entry);
        }
    }
    for entry in &unlisted {
        if !is_pack(&Js::of(entry))? {
            other.push(*entry);
        }
    }
    let setting_lines = |entries: &[&Value]| -> R<String> {
        let lines = entries
            .iter()
            .map(|entry| {
                let entry = Js::of(entry);
                Ok(format!(
                    "- {} / {}: learning review {}",
                    s(&entry, "role")?,
                    s(&entry, "action")?,
                    if yes(&entry, "learningReview")? {
                        "on"
                    } else {
                        "off"
                    }
                ))
            })
            .collect::<R<Vec<_>>>()?;
        Ok(list(lines, "None."))
    };

    let roles = map(&data.get("roles")?, |role| {
        Ok(format!(
            "- {} ({})",
            s(role, "slug")?,
            reuse(&role.get("threadReuse")?)
        ))
    })?;
    let mut out = vec![
        "Built-in roles:".to_owned(),
        list(roles, "None."),
        String::new(),
    ];
    if !inherited.is_empty() {
        out.push("Learning review settings on pack actions a role runs that another role ships (where none is set, as the pack ships it), by role:".into());
        out.push(setting_lines(&inherited)?);
        out.push(String::new());
    }
    if !other.is_empty() {
        out.push("Learning review settings on actions EO runs for itself, by role:".into());
        out.push(setting_lines(&other)?);
        out.push(String::new());
    }
    out.push("Actions an agent step can dispatch, by role, with the result keys each can return — a step must route every one:".into());
    out.push(list(catalog, "None."));
    out.push(String::new());
    out.push("Built-in functions a builtin step can run, with the results each can return:".into());
    let builtins = map(&data.get("builtins")?, |b| {
        Ok(format!(
            "- {}: {}",
            s(b, "action")?,
            join(&b.get("results")?, ", ")?
        ))
    })?;
    out.push(list(builtins, "None."));
    out.push(String::new());
    out.push("Entry rule kinds, beyond `field`, `description` and `workspace`:".into());
    let kinds = or_value(data.get("entryRuleKinds")?, json!([]));
    let kinds = map(&kinds, |entry| {
        Ok(format!(
            "- {}: asks for {}",
            s(entry, "kind")?,
            s(entry, "noun")?
        ))
    })?;
    out.push(list(kinds, "None."));
    Ok(out.join("\n"))
}

/// Port of `renderPipelines` (`apps/desktop/src/main/mcpHost/render.ts:1028`).
pub fn render_pipelines(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("pipelines")?, |p| {
        let archived = if null(p, "archivedAt")? {
            ""
        } else {
            " — archived"
        };
        Ok(format!(
            "- {} (id: {}){archived}",
            s(p, "name")?,
            s(p, "id")?
        ))
    })?;
    Ok(list(lines, "No pipelines on this project."))
}

/// `value?.[key] != null`, and the value.
fn loose_field<'a>(v: &'a Js<'_>, key: &str) -> R<Option<Js<'a>>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let found = v.get(key)?;
    Ok((!found.is_nullish()).then_some(found))
}

/// Port of `renderPipeline` (`apps/desktop/src/main/mcpHost/render.ts:1035`).
pub fn render_pipeline(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let steps = data.get("steps")?;
    if empty(&steps)? {
        return Ok("This pipeline has no steps yet.".into());
    }
    let mut lines = vec!["## Steps".to_owned(), String::new()];
    for step in iterate(&steps)? {
        let kind = step.get("type")?;
        let mut marks = vec![elem(&kind)];
        if step.get("id")?.strict_eq(&data.get("entryStepId")?) {
            marks.push("work enters here".into());
        }
        if yes(&step, "isTerminal")? {
            marks.push("terminal".into());
        }
        let agents = data.get("stepAgents")?;
        let shown = if agents.is_nullish() {
            Js::UNDEFINED
        } else {
            Js::owned(agents.get(&s(&step, "id")?)?.to_value())
        };
        if kind.is_str("agent") {
            if let Some(name) = loose_field(&shown, "name")? {
                marks.push(format!(
                    "agent \"{}\" (agentId: {}; kind {}, {}, {})",
                    t(&name),
                    or(&step.get("agentId")?, "none"),
                    or(&shown.get("kind")?, "?"),
                    or(&shown.get("provider")?, "?"),
                    or(&shown.get("model")?, "default model")
                ));
            } else {
                let agent = step.get("agentId")?;
                marks.push(if agent.is_null() {
                    "no agent".into()
                } else {
                    format!("agentId: {}", t(&agent))
                });
            }
        }
        lines.push(format!(
            "- {} (id: {}) [{}]",
            s(&step, "name")?,
            s(&step, "id")?,
            marks.join("; ")
        ));
        if let Some(problem) = loose_field(&shown, "problem")? {
            lines.push(format!("  {}", t(&problem)));
        }
        let reach = data.get("outsideReach")?.get(&s(&step, "id")?)?.to_value();
        if let Some(reach) = outside_reach_line(&Js::of(&reach)) {
            lines.push(format!("  {reach}"));
        }
        let version = step.get("moduleVersion")?;
        if kind.is_str("module") && !version.is_null() {
            lines.push(format!(
                "  runs module {} at {} — `moduleVersion: {}`",
                or(&step.get("entryAction")?, "?"),
                version_label(&version),
                t(&version)
            ));
        }
        let results = step.get("results")?;
        if gt_n(&results.get("length")?, 0.0) {
            let offered = map(&results, |result| {
                let comment = if yes(result, "requiresComment")? {
                    ", needs a comment"
                } else {
                    ""
                };
                Ok(format!(
                    "`{}` ({}{comment})",
                    s(result, "key")?,
                    s(result, "label")?
                ))
            })?;
            lines.push(format!(
                "  decided with item_decide: {}",
                offered.join(", ")
            ));
        }
        let watch = step.get("watch")?;
        if !watch.is_null() {
            let every_minutes = watch.destructure("everyMinutes")?;
            let give_up = watch.destructure("giveUpAfterHours")?;
            let minutes = t(&every_minutes);
            let every = format!(
                "every {minutes} {}",
                one(&every_minutes, "minute", "minutes")
            );
            lines.push(if watch::watch_never_gives_up(watch.to_value())? {
                format!("  keeps checking: {every}, never giving up — `watch: {{ \"everyMinutes\": {minutes}, \"neverGivesUp\": true }}`")
            } else {
                format!(
                    "  keeps checking: {every}, giving up after {} — `watch: {{ \"everyMinutes\": {minutes}, \"giveUpAfterHours\": {} }}`",
                    watch::watch_duration_words(give_up.to_number() * 3_600_000.0)?,
                    t(&give_up)
                )
            });
        }
    }
    lines.extend(
        [
            "",
            "## Routes",
            "",
            "A step's result key decides where its ticket goes next.",
            "",
        ]
        .map(String::from),
    );
    for route in iterate(&data.get("routes")?)? {
        let traversal = route.get("traversalLimit")?;
        let limit = if traversal.is_nullish() {
            String::new()
        } else {
            let n = t(&traversal);
            format!(
                " — taken at most {n} times since a person last commented, then held for one: `traversalLimit: {n}`"
            )
        };
        let label = route.get("label")?;
        let label = if label.truthy() {
            format!(" ({})", t(&label))
        } else {
            String::new()
        };
        lines.push(format!(
            "- from {} on `{}` → {}{label}{limit}",
            s(&route, "fromStepId")?,
            s(&route, "resultKey")?,
            s(&route, "target")?
        ));
    }
    let rules = data.get("entryRules")?;
    if gt_n(&rules.get("length")?, 0.0) {
        lines.extend(["", "## Entry rules", ""].map(String::from));
        lines.push(or(&data.get("entrySentence")?, ""));
        lines.push(String::new());
        lines.push(format!("`entryRules`: {}", json_text(&rules)?));
    }
    let webhook = data.get("webhook")?;
    if yes(&webhook, "entry")? {
        lines.extend(["", "## Webhook", ""].map(String::from));
        lines.push(if yes(&webhook, "unattended")? {
            format!(
                "{}{}(a card in `cards` with the kind `{WEBHOOK_UNATTENDED_CARD_KIND}`); no tool can.",
                "A webhook job files onto this pipeline, and a person has let what it delivers reach a step that sends without anybody reading it first. ",
                "Publishing reports that as a warning. Only a person can turn it off again, by pressing the button on the assistant's card for it ",
            )
        } else {
            format!(
                "{}A person can accept that for this pipeline by pressing the button on the assistant's card for it (\"{WEBHOOK_UNATTENDED_LABEL}\", a card in `cards` with the kind `{WEBHOOK_UNATTENDED_CARD_KIND}`); no tool can.",
                "A webhook job files onto this pipeline. Publishing is refused while a step that acts outside EO can be reached before a human step. ",
            )
        });
    }
    Ok(lines.join("\n"))
}

/// Port of `renderModules` (`apps/desktop/src/main/mcpHost/render.ts:1131`).
pub fn render_modules(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("modules")?, |module| {
        let approved = if null(module, "approvedAt")? {
            "**not approved** — a pipeline naming it will not publish"
        } else {
            "approved"
        };
        Ok(format!(
            "- {} (slug: {}, id: {}) — {approved}\n  {}\n  Tests: {}",
            s(module, "name")?,
            s(module, "slug")?,
            s(module, "id")?,
            s(module, "description")?,
            module_tests_line(&module.get("testRun")?, yes(module, "testsStale")?)?
        ))
    })?;
    Ok(list(lines, "No custom modules."))
}

/// A module's latest test run in one line.
fn module_tests_line(run: &Js<'_>, stale: bool) -> R<String> {
    if run.is_null() {
        return Ok("never run.".into());
    }
    let cases = run.get("cases")?;
    let passed = keep(&cases, |each| yes(each, "passed"))?.len();
    let coverage = run.get("coverage")?;
    let figures = format!(
        "{passed} of {} passed; line coverage {}%, branch coverage {}%",
        t(&cases.get("length")?),
        s(&coverage.get("lines")?, "percent")?,
        s(&coverage.get("branches")?, "percent")?
    );
    Ok(if stale {
        format!("{figures} — stale: the code or the cases changed since, and a re-run is due.")
    } else {
        format!("{figures}.")
    })
}

/// Port of `approvalWithdrawnNote` (`apps/desktop/src/main/mcpHost/render.ts:1149`).
pub fn approval_withdrawn_note(withdrawn: bool) -> Result<String, String> {
    Ok(if withdrawn {
        concat!(
            " This withdrew the module's approval: its test cases are no longer the ones that were approved, so steps that run it stop ",
            "and no pipeline naming it will publish until a person approves it again with module_approve, which runs every case."
        )
        .to_owned()
    } else {
        String::new()
    })
}

/// Port of `renderMachineSpecific` (`apps/desktop/src/main/mcpHost/render.ts:1165`).
pub fn render_machine_specific(warnings: Value, subject: Option<String>) -> Result<String, String> {
    machine_specific_text(
        &Js::of(&warnings),
        subject.as_deref().unwrap_or("the module"),
    )
}

fn machine_specific_text(warnings: &Js<'_>, subject: &str) -> R<String> {
    if empty(warnings)? {
        return Ok(String::new());
    }
    let lines = map(warnings, |warning| {
        Ok(format!(
            "- {}",
            machine_specific::describe_machine_specific_warning(warning.to_value())?
        ))
    })?;
    Ok(format!(
        "\n\nThese look like they only hold on this machine, and would break where {subject} is exported or shared. This is advice — nothing was refused because of it:\n{}",
        lines.join("\n")
    ))
}

/// `- ${description} (id: ${id})` and its source in a fence.
fn test_case(test: &Js<'_>) -> R<String> {
    Ok(format!(
        "- {} (id: {})\n\n```js\n{}\n```",
        s(test, "description")?,
        s(test, "id")?,
        s(test, "source")?
    ))
}

/// Port of `renderModuleTests` (`apps/desktop/src/main/mcpHost/render.ts:1175`).
pub fn render_module_tests(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(raw(&problem));
    }
    let lines = map(&data.get("tests")?, test_case)?;
    Ok(Value::from(list(lines, "This module has no test cases.")))
}

/// Port of `renderModuleVersions` (`apps/desktop/src/main/mcpHost/render.ts:1184`).
pub fn render_module_versions(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(raw(&problem));
    }
    let lines = map(&data.get("versions")?, |version| {
        let pinned = version.get("pinnedBy")?;
        let pinned = if empty(&pinned)? {
            String::new()
        } else {
            let names = map(&pinned, |name| Ok(format!("\"{}\"", t(name))))?;
            format!("; pinned by {}", names.join(", "))
        };
        Ok(format!(
            "- {}, saved {} — {}, {} test case(s){}{pinned}",
            version_label(&version.get("number")?),
            date_iso(&version.get("createdAt")?)?,
            if yes(version, "approved")? {
                "approved"
            } else {
                "not approved"
            },
            s(version, "testCount")?,
            if yes(version, "current")? {
                " (current)"
            } else {
                ""
            }
        ))
    })?;
    Ok(Value::from(list(lines, "This module has no versions.")))
}

/// Port of `renderModuleVersion` (`apps/desktop/src/main/mcpHost/render.ts:1199`).
pub fn render_module_version(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let version = data.get("version")?;
    if version.is_null() {
        return Ok(raw_or(&data.get("problem")?, "No such version."));
    }
    let tests = map(&version.get("tests")?, test_case)?;
    let mut lines = vec![
        format!(
            "{} of \"{}\"{} — {}.",
            version_label(&version.get("number")?),
            s(&version, "name")?,
            if yes(&version, "current")? {
                " (current)"
            } else {
                ""
            },
            if yes(&version, "approved")? {
                "approved"
            } else {
                "not approved"
            }
        ),
        elem(&version.get("description")?),
        String::new(),
        "Manifest:".into(),
        json_of(&version.get("manifest")?)?.unwrap_or_default(),
        String::new(),
        "Code:".into(),
        "```js".into(),
        elem(&version.get("code")?),
        "```".into(),
        String::new(),
        format!("Test cases ({}):", t(&version.get("tests")?.get("length")?)),
    ];
    if tests.is_empty() {
        lines.push("none".into());
    } else {
        lines.extend(tests);
    }
    Ok(Value::from(lines.join("\n")))
}

/// Port of `kindBindingLine` (`apps/desktop/src/main/mcpHost/render.ts:1231`).
pub fn kind_binding_line(slot: Value) -> Result<Value, String> {
    let slot = Js::of(&slot);
    let binding = slot.get("binding")?;
    let agents = slot.get("agents")?;
    let first_of = |key: &str, fallback: &str| -> R<String> {
        let first = agents.get("0")?;
        Ok(if first.is_nullish() {
            fallback.to_owned()
        } else {
            or(&first.get(key)?, fallback)
        })
    };
    let line = if binding.is_str("existing") {
        format!(
            "its steps would name {} ({})",
            first_of("name", "the agent of this kind here")?,
            first_of("id", "?")?
        )
    } else if binding.is_str("choose") {
        let named = map(&agents, |agent| {
            Ok(format!(
                "{} ({}, {})",
                s(agent, "name")?,
                s(agent, "id")?,
                s(agent, "backend")?
            ))
        })?;
        format!(
            "several agents here — choose one in agents: {}",
            named.join(", ")
        )
    } else if binding.is_str("create") {
        "no agent of this kind here, so one would be created from the document's prompt and its steps would name it".into()
    } else if binding.is_str("none") {
        "no agent of this kind here and no prompt to create one from, so its steps would name no agent".into()
    } else {
        return Ok(undefined_value());
    };
    Ok(Value::from(line))
}

/// `text.split("\n").map((line) => `    ${line}`).join("\n")`.
fn indent(text: &Js<'_>) -> R<String> {
    indented(text, "    ")
}

/// Port of `renderModuleTestRun` (`apps/desktop/src/main/mcpHost/render.ts:1244`).
pub fn render_module_test_run(run: Value) -> Result<String, String> {
    let run = Js::of(&run);
    let cases = run.get("cases")?;
    if empty(&cases)? {
        return Ok(
            "This module has no test cases, so nothing ran. Line and branch coverage are 0%."
                .into(),
        );
    }
    let mut lines = map(&cases, |each| {
        if yes(each, "passed")? {
            return Ok(format!("- passed: {}", s(each, "description")?));
        }
        let output = each.get("output")?;
        let shown = if trim(&output)?.is_empty() {
            String::new()
        } else {
            let units: Vec<u16> = text(&output, "slice")?.encode_utf16().collect();
            let tail = &units[units.len().saturating_sub(2000)..];
            let tail = Js::owned(json!(String::from_utf16_lossy(tail)));
            format!("\n  Output:\n{}", indent(&tail)?)
        };
        let failure = or_value(each.get("failure")?, json!(""));
        Ok(format!(
            "- **failed**: {}\n{}{shown}",
            s(each, "description")?,
            indent(&failure)?
        ))
    })?;
    let passed = keep(&cases, |each| yes(each, "passed"))?.len();
    let coverage = run.get("coverage")?;
    let (lines_of, branches) = (coverage.get("lines")?, coverage.get("branches")?);
    lines.push(String::new());
    lines.push(format!(
        "{passed} of {} passed. Line coverage {}% ({} of {} lines), branch coverage {}% ({} of {} branches).",
        t(&cases.get("length")?),
        s(&lines_of, "percent")?,
        s(&lines_of, "covered")?,
        s(&lines_of, "total")?,
        s(&branches, "percent")?,
        s(&branches, "covered")?,
        s(&branches, "total")?
    ));
    Ok(lines.join("\n"))
}

/// Where a declared name's value comes from, in the order a spawn asks.
fn declared_name_state(server: &Js<'_>, name: &Js<'_>, sources: Option<&Js<'_>>) -> R<String> {
    let in_source = |key: &str| -> R<bool> {
        match sources {
            Some(sources) => includes(&sources.get(key)?, name),
            None => Ok(false),
        }
    };
    if in_source("organisation")? {
        return Ok("set by your organisation".into());
    }
    if includes(&server.get("secretsSet")?, name)? {
        return Ok("set".into());
    }
    let unreadable = server.get("secretsUnreadable")?;
    if !unreadable.is_nullish() && includes(&unreadable, name)? {
        return Ok(UNREADABLE_SERVER_SECRET_LINE.to_lowercase());
    }
    if in_source("variables")? {
        return Ok(FROM_ENVIRONMENT_VARIABLES.to_lowercase());
    }
    Ok("not set".into())
}

fn mcp_server_line(server: &Js<'_>, sources: Option<&Js<'_>>) -> R<String> {
    let config = server.get("config")?;
    let transport = config.get("transport")?;
    let mut marks = if transport.is_str("stdio") {
        let mut parts = vec![elem(&config.get("command")?)];
        let args = config.get("args")?;
        parts.extend(iterate(&args)?.iter().map(elem));
        vec![format!("stdio: `{}`", parts.join(" "))]
    } else {
        vec![format!("{}: {}", t(&transport), s(&config, "url")?)]
    };
    if !transport.is_str("stdio") {
        let headers: Vec<String> = entries(&config.get("headers")?)?
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        if !headers.is_empty() {
            marks.push(format!("headers: {}", headers.join(", ")));
        }
    }
    let names = server.get("envNames")?;
    if gt_n(&names.get("length")?, 0.0) {
        let needs = map(&names, |name| {
            Ok(format!(
                "{} ({})",
                t(name),
                declared_name_state(server, name, sources)?
            ))
        })?;
        marks.push(format!("needs {}", needs.join(", ")));
    }
    if !yes(server, "enabled")? {
        marks.push("disabled — no agent is given it".into());
    }
    if !null(server, "archivedAt")? {
        marks.push("archived".into());
    }
    Ok(format!(
        "{} (id: {}) — {}",
        s(server, "name")?,
        s(server, "id")?,
        marks.join("; ")
    ))
}

/// Port of `renderMcpServers` (`apps/desktop/src/main/mcpHost/render.ts:1339`).
pub fn render_mcp_servers(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let sources = json!({
        "organisation": data.get("organisationSecrets")?.to_value(),
        "variables": data.get("environmentVariables")?.to_value(),
    });
    let sources = Js::of(&sources);
    let lines = map(&data.get("servers")?, |server| {
        Ok(format!("- {}", mcp_server_line(server, Some(&sources))?))
    })?;
    let mut out = vec![list(lines, "No MCP servers are catalogued.")];
    let keychain = data.get("keychain")?;
    let warning = keychain.get("warning")?;
    if !warning.is_null() {
        out.push(String::new());
        out.push(elem(&warning));
    }
    Ok(out.join("\n"))
}

/// `Nothing ${verb}: ${data.problem ?? "it refused."}`.
fn refused(data: &Js<'_>, lead: &str, fallback: &str) -> R<String> {
    Ok(format!("{lead}: {}", or(&data.get("problem")?, fallback)))
}

/// Port of `renderMcpServerSaved` (`apps/desktop/src/main/mcpHost/render.ts:1366`).
pub fn render_mcp_server_saved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "saved")? || null(&data, "server")? {
        return refused(&data, "Nothing was saved", "it refused.");
    }
    Ok(format!(
        "Saved {}\nIt is catalogued and nothing more — no agent is dispatched with it until it is attached to one.",
        mcp_server_line(&data.get("server")?, None)?
    ))
}

/// Port of `renderMcpServerSwitched` (`apps/desktop/src/main/mcpHost/render.ts:1381`).
pub fn render_mcp_server_switched(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let server = data.get("server")?;
    if server.is_null() {
        return refused(&data, "Nothing changed", "it refused.");
    }
    let switched = if yes(&server, "enabled")? {
        "Switched on"
    } else {
        "Switched off"
    };
    Ok(format!(
        "{switched}: {}\nIt takes effect on the next dispatch, not on a run already in flight.",
        mcp_server_line(&server, None)?
    ))
}

/// One catalogued skill, description and not body.
fn skill_line(skill: &Js<'_>) -> R<String> {
    let mut marks = Vec::new();
    if !yes(skill, "enabled")? {
        marks.push("disabled — not delivered at all".to_owned());
    }
    if yes(skill, "disableModelInvocation")? {
        marks.push("delivered, but not offered for the model to choose".into());
    }
    if !null(skill, "archivedAt")? {
        marks.push("archived".into());
    }
    let files = skill.get("files")?;
    if gt_n(&files.get("length")?, 0.0) {
        marks.push(format!("{} supporting file(s)", t(&files.get("length")?)));
    }
    if yes(skill, "locked")? {
        marks.push("locked by a person — no agent can change it".into());
    }
    let suffix = if marks.is_empty() {
        String::new()
    } else {
        format!(" — {}", marks.join("; "))
    };
    let owner = if skill.get("createdBy")?.is_str("agent") {
        "created by an agent"
    } else {
        "created by a person"
    };
    Ok(format!(
        "{} (slug: {}, id: {}, {owner}){suffix}\n  {}",
        s(skill, "name")?,
        s(skill, "slug")?,
        s(skill, "id")?,
        s(skill, "description")?
    ))
}

/// Port of `skillUsageLine` (`apps/desktop/src/main/mcpHost/render.ts:1427`).
pub fn skill_usage_line(usage: Value) -> Result<String, String> {
    usage_line(&Js::of(&usage))
}

fn usage_line(usage: &Js<'_>) -> R<String> {
    let delivered = usage.get("runsDelivered")?;
    if is_n(&delivered, 0.0) {
        return Ok("Usage: not delivered to any run yet.".into());
    }
    let runs = |count: &Js<'_>| format!("{} {}", t(count), one(count, "run", "runs"));
    let loaded = usage.get("lastLoadedAt")?;
    let last = if loaded.is_null() {
        "never loaded".to_owned()
    } else {
        format!("last loaded {}", date_iso(&loaded)?)
    };
    Ok(format!(
        "Usage: delivered to {}, loaded by {}, {last}; delivered to {} since its last load.",
        runs(&delivered),
        runs(&usage.get("runsLoaded")?),
        runs(&usage.get("deliveriesSinceLoad")?)
    ))
}

/// Port of `renderSkills` (`apps/desktop/src/main/mcpHost/render.ts:1450`).
pub fn render_skills(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("skills")?, |skill| {
        Ok(format!(
            "- {}\n  {} State: {}.{}",
            skill_line(skill)?,
            usage_line(&skill.get("usage")?)?,
            s(skill, "state")?,
            archive_line(&skill.get("archive")?)?
        ))
    })?;
    Ok(list(lines, "No skills are catalogued."))
}

/// Port of `renderSkillSaved` (`apps/desktop/src/main/mcpHost/render.ts:1470`).
pub fn render_skill_saved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "saved")? || null(&data, "skill")? {
        return refused(&data, "Nothing was saved", "it refused.");
    }
    let skill = data.get("skill")?;
    let line = skill_line(&skill)?;
    let body = text(&skill.get("body")?, "split")?;
    let warnings = machine_specific::skill_machine_specific_warnings(body)?;
    Ok(format!(
        "Saved {line}\nIt is catalogued and nothing more — no agent is dispatched with it until it is attached to one.{}",
        machine_specific_text(&Js::of(&warnings), "the skill")?
    ))
}

/// Port of `renderSkillSwitched` (`apps/desktop/src/main/mcpHost/render.ts:1488`).
pub fn render_skill_switched(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let skill = data.get("skill")?;
    if skill.is_null() {
        return refused(&data, "Nothing changed", "it refused.");
    }
    let switched = if yes(&skill, "enabled")? {
        "Switched on"
    } else {
        "Switched off"
    };
    Ok(format!(
        "{switched}: {}\nIt takes effect on the next dispatch, not on a run already in flight.",
        skill_line(&skill)?
    ))
}

/// `after ${runs} ${runs === 1 ? "run" : "runs"} without a load` (`runsWithoutLoadLabel`).
fn runs_without_load(runs: &Js<'_>) -> String {
    format!(
        "after {} {} without a load",
        t(runs),
        one(runs, "run", "runs")
    )
}

/// `skillAuthorLabel(author)`.
fn author_label(author: &Js<'_>) -> R<String> {
    Ok(t(&Js::of(&skills::skill_author_label(author.to_value())?)))
}

/// Who archived an archived skill, and EO why; empty for a live one.
fn archive_line(archive: &Js<'_>) -> R<String> {
    if archive.is_null() {
        return Ok(String::new());
    }
    let runs = archive.get("runsWithoutLoad")?;
    let why = if runs.is_null() {
        String::new()
    } else {
        format!(" {}", runs_without_load(&runs))
    };
    Ok(format!(
        " Archived by {}{why}; restoring version {} brings it back.",
        author_label(&archive.get("author")?)?,
        s(archive, "versionId")?
    ))
}

/// What EO reported about one write.
fn skill_report_lines(report: &Js<'_>) -> R<String> {
    if report.is_null() {
        return Ok(String::new());
    }
    if report.get("kind")?.is_str("unused") {
        return Ok(format!(
            "\n  Archived {}.",
            runs_without_load(&report.get("runsWithoutLoad")?)
        ));
    }
    let mut lines = vec![String::new(), "  Evidence:".to_owned()];
    for entry in iterate(&report.get("evidence")?)? {
        let key = entry.get("itemKey")?;
        let from = if key.is_null() {
            String::new()
        } else {
            format!(" (from {})", t(&key))
        };
        lines.push(format!(
            "  - memory entry {}{from}: {}",
            s(&entry, "entryId")?,
            or(&entry.get("body")?, "(no longer there)")
        ));
    }
    let keys = report.get("itemKeys")?;
    if gt_n(&keys.get("length")?, 0.0) {
        lines.push(format!("  Seen on {}.", join(&keys, ", ")?));
    }
    let diff = report.get("diff")?;
    if !diff.is_null() {
        lines.push("  What it changed:".into());
        lines.push("  ```diff".into());
        let trimmed = text(&diff, "trimEnd")?;
        let trimmed = Js::owned(json!(trimmed.trim_end_matches(is_js_whitespace)));
        lines.push(indented(&trimmed, "  ")?);
        lines.push("  ```".into());
    }
    Ok(lines.join("\n"))
}

/// Port of `renderSkillVersions` (`apps/desktop/src/main/mcpHost/render.ts:1520`).
pub fn render_skill_versions(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(raw(&problem));
    }
    let lines = map(&data.get("versions")?, |version| {
        let restored = version.get("restoredFrom")?;
        let restored = if restored.is_null() {
            String::new()
        } else {
            format!(" — restored version {}", t(&restored))
        };
        Ok(format!(
            "- {} by {}, {} (version id: {}){restored}\n  {}{}",
            s(version, "action")?,
            author_label(&version.get("author")?)?,
            date_iso(&version.get("createdAt")?)?,
            s(version, "id")?,
            s(version, "description")?,
            skill_report_lines(&version.get("report")?)?
        ))
    })?;
    Ok(Value::from(list(lines, "This skill has no versions.")))
}

/// Port of `renderSkillRestored` (`apps/desktop/src/main/mcpHost/render.ts:1533`).
pub fn render_skill_restored(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let skill = data.get("skill")?;
    if skill.is_null() {
        return refused(&data, "Nothing was restored", "it refused.");
    }
    Ok(format!(
        "Restored {}\nThe restore is a new version in its history; it takes effect on the next dispatch.",
        skill_line(&skill)?
    ))
}

/// Port of `renderSkillLocked` (`apps/desktop/src/main/mcpHost/render.ts:1539`).
pub fn render_skill_locked(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let skill = data.get("skill")?;
    if skill.is_null() {
        return refused(&data, "Nothing changed", "it refused.");
    }
    Ok(if yes(&skill, "locked")? {
        format!(
            "Locked {}\nNo agent can change it until a person unlocks it.",
            skill_line(&skill)?
        )
    } else {
        format!(
            "Unlocked {}\nAgents may change it again.",
            skill_line(&skill)?
        )
    })
}

/// Port of `renderAgentAttachments` (`apps/desktop/src/main/mcpHost/render.ts:1557`).
pub fn render_agent_attachments(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("attachments")?, |attachment| {
        let mut parts = Vec::new();
        for (key, words) in [
            ("mcpServerIds", "MCP servers"),
            ("skillIds", "skills"),
            ("cliToolIds", "command-line tools"),
        ] {
            let ids = attachment.get(key)?;
            if gt_n(&ids.get("length")?, 0.0) {
                parts.push(format!("{words}: {}", join(&ids, ", ")?));
            }
        }
        let attached = if parts.is_empty() {
            "nothing attached".to_owned()
        } else {
            parts.join("; ")
        };
        Ok(format!(
            "- agent {} — {attached}",
            s(attachment, "agentId")?
        ))
    })?;
    if lines.is_empty() {
        return Ok("No agent has anything attached.".into());
    }
    let mut lines = lines;
    lines.push(String::new());
    lines.push("agents_list says which agent each id is; mcp_servers_list, skills_list and cli_tools_list say what is attached.".into());
    Ok(lines.join("\n"))
}

/// One catalogued command-line tool.
fn cli_tool_line(tool: &Js<'_>) -> R<String> {
    let archived = if null(tool, "archivedAt")? {
        ""
    } else {
        " — archived: no agent is told about it until it is restored"
    };
    let description = tool.get("description")?;
    let description = if description.is_str("") {
        "No description yet.".to_owned()
    } else {
        t(&description)
    };
    Ok(format!(
        "{} (command: `{}`, id: {}){archived}\n  {description}",
        s(tool, "name")?,
        s(tool, "command")?,
        s(tool, "id")?
    ))
}

/// Port of `renderCliTools` (`apps/desktop/src/main/mcpHost/render.ts:1585`).
pub fn render_cli_tools(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("cliTools")?, |tool| {
        Ok(format!("- {}", cli_tool_line(tool)?))
    })?;
    Ok(list(lines, "No command-line tools are catalogued."))
}

/// Port of `renderCliToolSaved` (`apps/desktop/src/main/mcpHost/render.ts:1593`).
pub fn render_cli_tool_saved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "saved")? || null(&data, "cliTool")? {
        return refused(&data, "Nothing was saved", "it refused.");
    }
    Ok(format!(
        "Saved {}\nIt is catalogued and nothing more — no agent is told about it until it is attached to one with agent_attachments_set.",
        cli_tool_line(&data.get("cliTool")?)?
    ))
}

const CLI_TIMING: &str = "A CLI grants nothing: the agent is told the program exists and what it is for, and runs it through the shell it already has. EO checks it is installed when the agent is dispatched, and leaves out one it cannot find. A tick takes effect on the next dispatch, not on a run already in flight.";

/// Port of `renderAgentCliToolSet` (`apps/desktop/src/main/mcpHost/render.ts:1605`).
pub fn render_agent_cli_tool_set(data: Value, tools: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let tools = Js::of(&tools);
    let attachments = data.get("attachments")?;
    if attachments.is_null() {
        return refused(&data, "Nothing changed", "it refused.");
    }
    let agent = t(&attachments.destructure("agentId")?);
    let ids = attachments.destructure("cliToolIds")?;
    let done = |mut lines: Vec<String>| {
        lines.push(String::new());
        lines.push(CLI_TIMING.into());
        lines.join("\n")
    };
    if empty(&ids)? {
        return Ok(done(vec![format!(
            "Agent {agent} is told about no command-line tools."
        )]));
    }
    if tools.is_null() {
        let mut lines = vec![format!(
            "Agent {agent} has these command-line tools attached:"
        )];
        lines.extend(map(&ids, |id| Ok(format!("- {}", t(id))))?);
        return Ok(done(lines));
    }
    let rows = map(&ids, |id| {
        Ok(tools
            .find("tools", |tool| Ok(tool.get("id")?.strict_eq(id)))?
            .cloned())
    })?;
    let line = |tool: &Value| -> R<String> {
        let tool = Js::of(tool);
        Ok(format!(
            "- {} (`{}`, id: {})",
            s(&tool, "name")?,
            s(&tool, "command")?,
            s(&tool, "id")?
        ))
    };
    let mut told = Vec::new();
    let mut archived = Vec::new();
    for row in rows.iter().flatten() {
        if null(&Js::of(row), "archivedAt")? {
            told.push(line(row)?);
        } else {
            archived.push(line(row)?);
        }
    }
    let mut lines = if told.is_empty() {
        vec![format!(
            "Agent {agent} will be told about no command-line tools."
        )]
    } else {
        let mut lines = vec![format!("Agent {agent} will be told about:")];
        lines.extend(told);
        lines
    };
    if !archived.is_empty() {
        lines.push(String::new());
        lines.push("Attached, and archived, so not told:".into());
        lines.extend(archived);
    }
    Ok(done(lines))
}

const ATTACHMENT_TIMING: &str = "Nothing else is added to the agent's surface: it has what is delivered here, its own instructions, and the `eo` server every agent already has. A tick takes effect on the next dispatch, not on a run already in flight.";

const ATTACHMENT_IDS: &str = "agents_list says which agent each id is; mcp_servers_list and skills_list say what is attached.";

/// What one attached id is: `delivered`, `withheld` or `unknown`, its label and the reason.
type Classified = (&'static str, String, String);

/// One attached id, against the catalogue row it points at.
fn classify_attached(ids: &Js<'_>, rows: &Js<'_>, kind: &str, servers: bool) -> R<Vec<Classified>> {
    map(ids, |id| {
        if rows.is_null() {
            return Ok(("unknown", format!("{kind} {}", t(id)), String::new()));
        }
        let Some(row) = rows.find("rows", |candidate| Ok(candidate.get("id")?.strict_eq(id)))?
        else {
            return Ok((
                "withheld",
                format!("{kind} {}", t(id)),
                "no longer in the catalogue".into(),
            ));
        };
        let row = Js::of(row);
        let label = format!("{kind} {} (id: {})", s(&row, "name")?, s(&row, "id")?);
        let withheld_for = if servers {
            let name = text(&row.get("name")?, "trim")?;
            let reserved = mcp_servers::reserved_mcp_server_name(name)?;
            (!reserved.is_null()).then_some("using a name EO keeps for a server of its own")
        } else {
            None
        };
        let deliverable = yes(&row, "enabled")? && null(&row, "archivedAt")?;
        if deliverable && withheld_for.is_none() {
            return Ok(("delivered", label, String::new()));
        }
        let mut reasons = Vec::new();
        if !yes(&row, "enabled")? {
            reasons.push("disabled");
        }
        if !null(&row, "archivedAt")? {
            reasons.push("archived");
        }
        reasons.extend(withheld_for);
        Ok(("withheld", label, reasons.join(" and ")))
    })
}

/// Port of `renderAgentAttachmentSet` (`apps/desktop/src/main/mcpHost/render.ts:1650`).
pub fn render_agent_attachment_set(
    data: Value,
    servers: Value,
    skills: Value,
) -> Result<String, String> {
    let data = Js::of(&data);
    let attachments = data.get("attachments")?;
    if attachments.is_null() {
        return refused(&data, "Nothing changed", "it refused.");
    }
    let agent = t(&attachments.destructure("agentId")?);
    let server_ids = attachments.destructure("mcpServerIds")?;
    let skill_ids = attachments.destructure("skillIds")?;
    let mut found = classify_attached(&server_ids, &Js::of(&servers), "MCP server", true)?;
    found.extend(classify_attached(
        &skill_ids,
        &Js::of(&skills),
        "skill",
        false,
    )?);
    let close = |mut lines: Vec<String>| {
        lines.extend([
            String::new(),
            ATTACHMENT_TIMING.into(),
            ATTACHMENT_IDS.into(),
        ]);
        lines.join("\n")
    };
    let nothing = format!("Agent {agent} will be dispatched with nothing out of either catalogue.");
    if found.is_empty() {
        return Ok(close(vec![nothing]));
    }
    let of = |state: &str| {
        found
            .iter()
            .filter(move |entry| entry.0 == state)
            .collect::<Vec<_>>()
    };
    let (delivered, withheld, unknown) = (of("delivered"), of("withheld"), of("unknown"));
    let mut lines = if !delivered.is_empty() {
        let mut lines = vec![format!("Agent {agent} will be dispatched with:")];
        lines.extend(delivered.iter().map(|entry| format!("- {}", entry.1)));
        lines
    } else if !unknown.is_empty() {
        vec![format!(
            "Agent {agent} is attached to the {} below.",
            if unknown.len() == 1 {
                "entry"
            } else {
                "entries"
            }
        )]
    } else {
        vec![nothing]
    };
    if !withheld.is_empty() {
        lines.push(String::new());
        lines.push("Attached, and not delivered:".into());
        lines.extend(
            withheld
                .iter()
                .map(|entry| format!("- {} — {}", entry.1, entry.2)),
        );
        lines.push(String::new());
        lines.push("A disabled or archived entry stays attached and can be switched back on — mcp_server_set_enabled and skill_set_enabled are what make the next dispatch include one.".into());
    }
    if !unknown.is_empty() {
        lines.push(String::new());
        lines.push("Attached, and EO could not read the catalogue back to say whether these are delivered:".into());
        lines.extend(unknown.iter().map(|entry| format!("- {}", entry.1)));
    }
    Ok(close(lines))
}

/// Port of `renderSettings` (`apps/desktop/src/main/mcpHost/render.ts:1774`).
pub fn render_settings(data: Value) -> Result<String, String> {
    settings_text(&Js::of(&data))
}

fn settings_text(data: &Js<'_>) -> R<String> {
    let days = data.get("archiveAfterDays")?;
    let archive = if days.is_null() {
        "never — finished tickets stay on the project".to_owned()
    } else if is_n(&days, 0.0) {
        "as soon as a ticket is finished".to_owned()
    } else {
        format!("{} day(s) after a ticket is finished", t(&days))
    };
    let pull = data.get("jiraPullMinutes")?;
    let pull = if pull.is_null() {
        "off".to_owned()
    } else {
        format!("every {} minute(s)", t(&pull))
    };
    let prefix = s(data, "branchPrefix")?;
    Ok([
        format!(
            "- do not disturb: {}",
            if yes(data, "doNotDisturb")? { "on — no notifications" } else { "off" }
        ),
        format!("- archive finished work: {archive}"),
        format!("- Jira pull: {pull}"),
        format!("- branch prefix: {prefix} (branches are named {prefix}/<KEY>)"),
        format!(
            "- pipeline versions to keep: {} per pipeline (older ones are deleted at that pipeline's next save, except the current one and any a ticket is bound to)",
            s(data, "pipelineVersionsToKeep")?
        ),
        format!(
            "- module versions to keep: {} per module (older ones are deleted at that module's next save, never the current one)",
            s(data, "moduleVersionsToKeep")?
        ),
    ]
    .join("\n"))
}

/// Port of `renderGuards` (`apps/desktop/src/main/mcpHost/render.ts:1795`).
pub fn render_guards(data: Value) -> Result<String, String> {
    guards_text(&Js::of(&data))
}

fn guards_text(data: &Js<'_>) -> R<String> {
    let minutes = |key: &str| -> R<String> {
        Ok(number_to_string(math_round(
            data.get(key)?.to_number() / 60_000.0,
        )))
    };
    let budget = |key: &str| -> R<String> {
        let cents = data.get(key)?;
        Ok(if cents.is_null() {
            "none".into()
        } else {
            money(&cents)
        })
    };
    let silence = if gt_n(&data.get("inactivityTimeoutMs")?, 0.0) {
        format!(
            "- silence before a run is ended: {} minutes with no word from its backend and no tool running",
            minutes("inactivityTimeoutMs")?
        )
    } else {
        "- silence before a run is ended: off".to_owned()
    };
    let trial_budget = data.get("trialBudgetCentsPerDraft")?;
    let trial_budget = if trial_budget.is_null() {
        "none (the daily budget still applies)".to_owned()
    } else {
        format!("{}¢", t(&trial_budget))
    };
    let memory = data.get("runMemoryMaxMb")?;
    let memory = if memory.is_null() {
        "EO's default for this machine — three quarters of its memory, shared across the global concurrency cap".to_owned()
    } else {
        format!("{} MB", t(&memory))
    };
    Ok([
        format!(
            "- concurrency: {} global, {} per repository, {} per agent",
            s(data, "globalConcurrency")?,
            s(data, "perRepositoryConcurrency")?,
            s(data, "perAgentConcurrency")?
        ),
        format!("- attempts per ticket: {}", s(data, "perItemAttemptLimit")?),
        format!("- run timeout: {} minutes", minutes("wallClockTimeoutMs")?),
        silence,
        format!("- per-ticket budget: {}", budget("perItemBudgetCents")?),
        format!("- daily budget: {}", budget("dailyBudgetCents")?),
        format!(
            "- free-text replies to a parked builtin or module step: {}",
            if yes(data, "interpretReplies")? { "read by the system agent" } else { "handed straight back to the step" }
        ),
        format!(
            "- agent-to-agent mentions on one ticket: {} before a person has to comment",
            s(data, "agentMentionDepth")?
        ),
        format!(
            "- watch round trips per ticket: {} sends by steps that keep checking before a person has to comment",
            s(data, "watchRoundTripsPerItem")?
        ),
        format!(
            "- memory given whole: up to {} characters, past which a small model picks what bears on the task",
            s(data, "memoryDeliveryChars")?
        ),
        format!(
            "- an agent-written, unlocked skill nobody loads: stale after {} runs given it in a row without a load, archived by EO after {}; a person's skill and a locked one are never archived automatically",
            s(data, "skillStaleAfterRuns")?,
            s(data, "skillArchiveAfterRuns")?
        ),
        format!(
            "- a skill's body as an agent writes it: at most {} characters, past which detail goes in a file under references/; a write that shortens a longer body is taken, and a person's write is never held to it",
            s(data, "skillMaxBodyChars")?
        ),
        format!(
            "- trial items while their draft's conversation is open: {}",
            if yes(data, "trialsFirst")? {
                "dispatched ahead of live work (the order only; concurrency is unchanged)"
            } else {
                "dispatched by priority and age like everything else"
            }
        ),
        format!(
            "- rounds of a draft's test items before testing stops and asks the person: {}",
            s(data, "trialRoundsPerDraft")?
        ),
        format!("- budget for testing one draft: {trial_budget}"),
        format!(
            "- the same step failing with the same result in two rounds in a row: {}",
            if yes(data, "trialStopOnRepeatedFailure")? { "stops testing and asks the person" } else { "does not stop testing" }
        ),
        format!("- memory one run's processes may use together: {memory}. Applies only on Linux where a systemd user manager is reachable, where each run starts in a systemd scope of its own and a run that runs out of memory stops alone and parks; elsewhere runs start without a limit"),
        "- the system agent: of the limits on a run, only the attempt limit applies to it. No concurrency cap, run timeout, silence limit, budget or mention limit holds it back, and what it spends still counts towards the budgets".to_owned(),
    ]
    .join("\n"))
}

/// "of which Memory upkeep: $0.04", or nothing when every cent was a run's.
fn side_call_share(lines: &Js<'_>) -> R<String> {
    if empty(lines)? {
        return Ok(String::new());
    }
    let parts = map(lines, |line| {
        Ok(format!(
            "{}: {}",
            s(line, "label")?,
            money(&line.get("costCents")?)
        ))
    })?;
    Ok(format!(" (of which {})", parts.join(", ")))
}

/// Port of `renderSpend` (`apps/desktop/src/main/mcpHost/render.ts:1858`).
pub fn render_spend(report: Value) -> Result<String, String> {
    let report = Js::of(&report);
    let mut lines = vec![format!(
        "- {}, across every ticket: {}{}",
        s(&report, "date")?,
        money(&report.get("dailyCostCents")?),
        side_call_share(&report.get("dailySideCalls")?)?
    )];
    let trial = report.get("dailyTrialCostCents")?;
    if gt_n(&trial, 0.0) {
        lines.push(format!(
            "- of that, testing pipeline drafts with real runs (trial tickets): {}",
            money(&trial)
        ));
    }
    let item = report.get("item")?;
    if !item.is_null() {
        let cost = item.get("costCents")?;
        let nothing = if is_n(&cost, 0.0) {
            " — nothing has run on it yet, or that is not a ticket EO has; ticket_get says which"
        } else {
            ""
        };
        lines.push(format!(
            "- ticket {}, every run against it: {}{}{nothing}",
            s(&item, "itemId")?,
            money(&cost),
            side_call_share(&item.get("sideCalls")?)?
        ));
    }
    lines.push(String::new());
    lines.push(
        concat!(
            "These are the figures the daily and per-ticket budget guardrails are measured against: a run, other than the system agent's, stops the moment ",
            "either one reaches its budget. guardrails_get says what those budgets are, and guardrails_set changes them."
        )
        .into(),
    );
    Ok(lines.join("\n"))
}

/// Port of `renderWorktrees` (`apps/desktop/src/main/mcpHost/render.ts:1881`).
pub fn render_worktrees(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("worktrees")?, |worktree| {
        let changes = worktree.get("uncommittedChanges")?;
        let dirty = if gt_n(&changes, 0.0) {
            format!(", **{} uncommitted change(s)**", t(&changes))
        } else {
            String::new()
        };
        let in_use = if yes(worktree, "inUse")? {
            ", in use by a run"
        } else {
            ""
        };
        Ok(format!(
            "- {} ({}): {}{dirty}{in_use}",
            t(&worktree.destructure("itemKey")?),
            t(&worktree.destructure("repositoryName")?),
            t(&worktree.destructure("branch")?)
        ))
    })?;
    Ok(list(lines, "EO is holding no worktrees."))
}

/// Port of `renderRuntimes` (`apps/desktop/src/main/mcpHost/render.ts:1915`).
pub fn render_runtimes(entries: Value) -> Result<String, String> {
    let entries = Js::of(&entries);
    let lines = map(&entries, |entry| {
        let provider = entry.destructure("provider")?;
        let runtime = entry.destructure("runtime")?;
        if runtime.is_null() {
            return Ok(format!(
                "{}{}",
                format_args!(
                    "- `{}` — no managed runtime: it either runs inside EO's own process and shells out to nothing, or it ",
                    t(&provider)
                ),
                "is not a backend EO knows how to fetch. Either way there is nothing to install and nothing to enable."
            ));
        }
        let source = runtime.get("source")?;
        let managed = if source.is_str("cache") {
            let version = runtime.get("version")?;
            format!(
                "installed{}",
                if version.is_null() {
                    String::new()
                } else {
                    format!(" (version {})", t(&version))
                }
            )
        } else if source.is_str("configured") {
            format!(
                "not used — an executable path set by hand points at {}",
                or(&runtime.get("path")?, "somewhere else")
            )
        } else {
            "not installed".to_owned()
        };
        let mut lines = vec![
            format!(
                "- {} (provider `{}`, published by {})",
                s(&runtime, "label")?,
                s(&runtime, "id")?,
                s(&runtime, "publisher")?
            ),
            format!("  - EO's managed copy: {managed}"),
            format!(
                "  - enabled: {}",
                if matches!(runtime.get("enabled")?.kind(), Kind::Bool(false)) {
                    "no — EO will not select its managed copy, and any step owned by an agent on this backend parks"
                } else {
                    "yes"
                }
            ),
            format!(
                "  - automatic updates: {}",
                if matches!(runtime.get("automaticUpdates")?.kind(), Kind::Bool(true)) {
                    "on"
                } else {
                    "off"
                }
            ),
        ];
        let auth = runtime.get("auth")?;
        let state = auth.get("state")?;
        lines.push(if state.is_str("signed_in") {
            let account = auth.get("account")?;
            let method = auth.get("method")?;
            let who = if account.is_null() && method.is_null() {
                String::new()
            } else {
                let parts: Vec<String> = [&account, &method].iter().filter(|p| !p.is_null()).map(|p| elem(p)).collect();
                format!(" ({})", parts.join(", "))
            };
            format!("  - signed in: yes{who}")
        } else if state.is_str("signed_out") {
            "  - signed in: no — it is installed but nothing can run on it until someone signs in from Agents → Runtimes".to_owned()
        } else {
            let problem = auth.get("problem")?;
            let why = if problem.is_null() { String::new() } else { format!(" ({})", t(&problem)) };
            format!("  - signed in: EO could not tell{why}")
        });
        let runtime_state = runtime.get("state")?;
        if !runtime_state.is_undefined() {
            lines.push(format!("  - state: {}", t(&runtime_state)));
        }
        let problem = runtime.get("problem")?;
        if !problem.is_nullish() {
            lines.push(format!("  - problem: {}", t(&problem)));
        }
        let components = or_value(runtime.get("components")?, json!([]));
        let missing = keep(&components, |component| Ok(!yes(component, "installed")?))?;
        if !missing.is_empty() {
            let names = missing
                .iter()
                .map(|c| {
                    let c = Js::of(c);
                    Ok(format!("{} {}", s(&c, "label")?, s(&c, "version")?))
                })
                .collect::<R<Vec<_>>>()?;
            lines.push(format!("  - still to fetch: {}", names.join(", ")));
        }
        let users = or_value(runtime.get("usedBy")?, json!([]));
        if gt_n(&users.get("length")?, 0.0) {
            let names = map(&users, |agent| {
                Ok(format!(
                    "{}{}",
                    s(agent, "name")?,
                    if yes(agent, "enabled")? {
                        ""
                    } else {
                        " (disabled)"
                    }
                ))
            })?;
            lines.push(format!("  - agents on it: {}", names.join(", ")));
        }
        let package = runtime.get("packageName")?;
        lines.push(if package.is_null() {
            "  - nobody publishes a build of this for the machine EO is on".to_owned()
        } else {
            format!(
                "  - what an install would fetch: {}@{} — runtime_describe says how big that is",
                t(&package),
                or(&runtime.get("packageVersion")?, "unknown")
            )
        });
        Ok(lines.join("\n"))
    })?;
    Ok(list(lines, "EO knows of no agent runtimes."))
}

/// Port of `renderRuntimeDescription` (`apps/desktop/src/main/mcpHost/render.ts:1978`).
pub fn render_runtime_description(runtime: Value, data: Value) -> Result<String, String> {
    let runtime = Js::of(&runtime);
    let data = Js::of(&data);
    let package = data.get("packageName")?;
    let package = if package.is_null() {
        "none published for the machine EO is on".to_owned()
    } else {
        format!(
            "{}@{}",
            t(&package),
            or(&data.get("packageVersion")?, "unknown")
        )
    };
    let mut lines = vec![
        format!(
            "{}, published by {}.",
            s(&runtime, "label")?,
            s(&runtime, "publisher")?
        ),
        format!("- terms: {}", s(&runtime, "termsUrl")?),
        format!("- package: {package}"),
    ];
    let source = data.get("sourceUrl")?;
    if !source.is_null() {
        lines.push(format!("- tarball: {}", t(&source)));
    }
    let bytes = data.get("unpackedBytes")?;
    lines.push(if is_n(&bytes, 0.0) {
        "- size on disk: not known".to_owned()
    } else {
        format!(
            "- size on disk: {} MB unpacked (the transfer itself is gzipped and smaller)",
            to_fixed(bytes.to_number() / 1_000_000.0, 1)
        )
    });
    let problem = data.get("problem")?;
    if !problem.is_null() {
        lines.push(format!("- {}", t(&problem)));
    }
    lines.push(String::new());
    lines.push(
        concat!(
            "Nothing has been downloaded by this call. runtime_install is what fetches it, and it sits behind the ",
            "destructive-operations switch — so the download is a decision someone makes with these numbers in front of them."
        )
        .into(),
    );
    Ok(lines.join("\n"))
}

// ── Writes ──────────────────────────────────────────────────────────

/// Port of `renderCommentPosted` (`apps/desktop/src/main/mcpHost/render.ts:2009`).
pub fn render_comment_posted(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let id = data.get("commentId")?;
    if id.is_null() {
        return Ok(raw_or(&data.get("problem")?, "Nothing was posted."));
    }
    Ok(Value::from(if yes(&data, "resumedRun")? {
        format!(
            "Comment posted ({}). Someone was waiting on this, so their run has resumed.",
            t(&id)
        )
    } else {
        format!("Comment posted ({}).", t(&id))
    }))
}

/// Port of `renderCommentPinned` (`apps/desktop/src/main/mcpHost/render.ts:2016`).
pub fn render_comment_pinned(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "found")? {
        return Ok(concat!(
            "Nothing was pinned or unpinned: EO has no comment with that id. Read the ids off ticket_get, which lists the ",
            "thread and marks what is already pinned, rather than constructing one. Nothing has changed."
        )
        .into());
    }
    Ok(if yes(&data, "pinned")? {
        "Comment pinned. It now survives context truncation, so every agent that works this ticket reads it however long the thread gets — and on a feature it is carried into every story underneath."
    } else {
        "Comment unpinned. It is still in the thread, but it is now ordinary chatter and can be dropped from an agent's context once the thread is too long to fit."
    }
    .into())
}

/// The rule a dependency is waited for by, after its line in "Waits for".
fn wait_clause(dep: &Js<'_>) -> R<String> {
    let wait = dep.get("wait")?;
    if wait.is_str("reached") {
        return Ok(format!(
            " — wait: \"reached\", step: \"{}\" (released once it gets there)",
            or(
                &dep.get("waitStepName")?,
                "a step its pipeline no longer has"
            )
        ));
    }
    if wait.is_str("none") {
        return Ok(" — wait: \"none\" (linked, never waited for)".into());
    }
    Ok(String::new())
}

/// Port of `renderItemUpdated` (`apps/desktop/src/main/mcpHost/render.ts:2043`).
pub fn render_item_updated(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if yes(&data, "updated")? {
        let dependencies = data.get("dependencies")?;
        return Ok(if dependencies.is_undefined() {
            "Ticket updated.".into()
        } else {
            format!(
                "Ticket updated. {}",
                dependency_change_sentences(&dependencies)?
            )
        });
    }
    let problem = data.get("problem")?;
    Ok(if problem.is_null() {
        "Nothing was updated — the request named no field to change.".into()
    } else {
        format!("Nothing was updated: {}", t(&problem))
    })
}

/// What a change to what an item waits for did.
fn dependency_change_sentences(change: &Js<'_>) -> R<String> {
    let mut sentences = Vec::new();
    let added = change.get("added")?;
    if gt_n(&added.get("length")?, 0.0) {
        sentences.push(format!("It now waits for {}.", join(&added, ", ")?));
    }
    let removed = change.get("removed")?;
    if gt_n(&removed.get("length")?, 0.0) {
        sentences.push(format!("It no longer waits for {}.", join(&removed, ", ")?));
    }
    let updated = change.get("updated")?;
    if !updated.is_undefined() && gt_n(&updated.get("length")?, 0.0) {
        sentences.push(format!(
            "The rule it waits by changed for {}.",
            join(&updated, ", ")?
        ));
    }
    if yes(change, "freed")? {
        sentences.push(
            "Nothing it waits for is still open, so it can be picked up on the next tick.".into(),
        );
    } else {
        let still = change.get("stillWaitsFor")?;
        if gt_n(&still.get("length")?, 0.0) {
            sentences.push(format!(
                "It still waits for {}, until each finishes or reaches the step it is waited for at.",
                join(&still, ", ")?
            ));
        }
    }
    sentences.push("A comment on it says what changed.".into());
    let warnings = or_value(change.get("warnings")?, json!([]));
    for warning in iterate(&warnings)? {
        sentences.push(format!("Warning: {}", t(&warning)));
    }
    Ok(sentences.join(" "))
}

/// ` Run ${id} was cancelled${after}.`, or nothing.
fn cancelled_run(data: &Js<'_>, after: &str) -> R<String> {
    let id = data.get("cancelledRunId")?;
    Ok(if id.is_null() {
        String::new()
    } else {
        format!(" Run {} was cancelled{after}.", t(&id))
    })
}

/// Port of `renderMoved` (`apps/desktop/src/main/mcpHost/render.ts:2071`).
pub fn render_moved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let cancelled = cancelled_run(&data, " to make room")?;
    let comment = if null(&data, "commentId")? {
        ""
    } else {
        " Your note was posted above the move."
    };
    Ok(format!("Ticket moved.{cancelled}{comment}"))
}

/// Port of `renderMovedToVersion` (`apps/desktop/src/main/mcpHost/render.ts:2077`).
pub fn render_moved_to_version(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let from = or(&data.get("fromVersion")?, "?");
    let to = or(&data.get("toVersion")?, "?");
    Ok(if yes(&data, "queued")? {
        format!(
            "Sent to the organisation's record: the ticket moves from version {from} to version {to} {}",
            "when the record applies it, and the binding and its comment reach this desktop on the next sync."
        )
    } else {
        format!(
            "Ticket moved from version {from} to version {to} of its pipeline. Its step is unchanged; from here it is routed and dispatched by version {to}, and a comment on its thread says so."
        )
    })
}

/// Port of `renderDecided` (`apps/desktop/src/main/mcpHost/render.ts:2090`).
pub fn render_decided(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let step = data.get("toStepName")?;
    let place = if step.is_null() {
        "on".to_owned()
    } else {
        format!("to \"{}\"", t(&step))
    };
    let comment = if null(&data, "commentId")? {
        ""
    } else {
        " Your comment was posted above the move."
    };
    Ok(format!(
        "Decision recorded. The ticket moved {place}.{comment}"
    ))
}

/// Port of `renderHeld` (`apps/desktop/src/main/mcpHost/render.ts:2099`).
pub fn render_held(data: Value) -> Result<String, String> {
    Ok(format!(
        "Ticket held where it is. The scheduler will not pick it up until it is resumed.{}",
        cancelled_run(&Js::of(&data), "")?
    ))
}

/// Port of `renderResumed` (`apps/desktop/src/main/mcpHost/render.ts:2104`).
pub fn render_resumed(data: Value) -> Result<String, String> {
    Ok(format!(
        "Hold cleared. The ticket is dispatchable again from the step it was already on.{}",
        cancelled_run(&Js::of(&data), "")?
    ))
}

/// Port of `renderArchived` (`apps/desktop/src/main/mcpHost/render.ts:2109`).
pub fn render_archived(data: Value) -> Result<String, String> {
    Ok(if yes(&Js::of(&data), "archived")? {
        "Ticket archived. Nothing was deleted — it is still readable through tickets_list_archived."
    } else {
        "Ticket restored to the project."
    }
    .into())
}

/// Port of `renderRunCancelled` (`apps/desktop/src/main/mcpHost/render.ts:2115`).
pub fn render_run_cancelled(data: Value) -> Result<String, String> {
    Ok(if yes(&Js::of(&data), "cancelled")? {
        "Run cancelled. Whatever it had not finished is gone."
    } else {
        "That run was not running."
    }
    .into())
}

/// `["...:", "", ...problems.map((p) => `- ${p.message}`)]`.
fn problem_lines(lead: &str, problems: &Js<'_>) -> R<Vec<String>> {
    let mut lines = vec![lead.to_owned(), String::new()];
    lines.extend(map(problems, |p| Ok(format!("- {}", s(p, "message")?)))?);
    Ok(lines)
}

/// Port of `renderPipelineProblems` (`apps/desktop/src/main/mcpHost/render.ts:2119`).
pub fn render_pipeline_problems(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let problems = data.get("problems")?;
    let verdict = if empty(&problems)? {
        vec!["The graph is valid. pipeline_save would publish it.".to_owned()]
    } else {
        problem_lines("This graph would not publish:", &problems)?
    };
    let mut reaching = Vec::new();
    for (step, reach) in entries(&data.get("outsideReach")?)? {
        if let Some(line) = outside_reach_line(&reach) {
            reaching.push(format!("- {step}: {line}"));
        }
    }
    if reaching.is_empty() {
        return Ok(verdict.join("\n"));
    }
    let mut lines = verdict;
    lines.extend(["", "## Steps that act outside EO", ""].map(String::from));
    lines.extend(reaching);
    Ok(lines.join("\n"))
}

/// A step's reach outside EO in a line, or nothing for a step with none.
fn outside_reach_line(reach: &Js<'_>) -> Option<&'static str> {
    if reach.is_str("sends") {
        return Some(
            "sends outside EO (a builtin or module with side effects, or a connector its agents can reach) — on a trial, redirect or mock it unless the person wants it real",
        );
    }
    if reach.is_str("creates") {
        return Some(
            "creates work items (a module declaring needs.create) — a module on a trial item may not create any, so mock it on a trial",
        );
    }
    None
}

/// Port of `renderPipelineSaved` (`apps/desktop/src/main/mcpHost/render.ts:2148`).
pub fn render_pipeline_saved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "saved")? {
        return Ok(problem_lines("Nothing was published:", &data.get("problems")?)?.join("\n"));
    }
    let version = data.get("version")?;
    let version = if version.is_null() {
        String::new()
    } else {
        format!(" It is {}.", version_label(&version))
    };
    let published = format!(
        "Pipeline published. Every step and route in the graph you sent is now what EO runs for work entering from now on.{version} {}",
        "Anything already mid-flight finishes on the version it entered on."
    );
    let off = data.get("watchTurnedOff")?;
    if empty(&off)? {
        return Ok(published);
    }
    let mut lines = vec![
        published,
        String::new(),
        "Keep checking is now off on these steps — each now runs once:".to_owned(),
    ];
    lines.extend(map(&off, |step| {
        Ok(format!(
            "- {} (id: {})",
            s(step, "name")?,
            s(step, "stepId")?
        ))
    })?);
    lines.push("If that was not meant, publish again with each step's `watch` as pipeline_get showed it. Leaving `watch` out keeps a step's setting; `null` turns it off.".into());
    Ok(lines.join("\n"))
}

/// Port of `renderSuggested` (`apps/desktop/src/main/mcpHost/render.ts:2180`).
pub fn render_suggested(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "suggested")? {
        return refused(
            &data,
            "Nothing was suggested",
            "the organisation's server did not take it.",
        );
    }
    let key = data.get("itemKey")?;
    let key = if key.is_null() {
        String::new()
    } else {
        format!(" It is {}.", t(&key))
    };
    Ok(format!(
        "Suggested. This machine's copy of the pipeline went to your organisation's server as a change for an administrator to approve or send back, and the conversation about it happens in that item's thread.{key} Until somebody approves it, nothing here has changed for anybody else — and this machine's copy is now marked as edited locally."
    ))
}

/// `${field} ${before ?? "—"} → ${after ?? "—"}`, per changed field.
fn field_changes(fields: &Js<'_>) -> R<String> {
    Ok(map(fields, |field| {
        Ok(format!(
            "{} {} → {}",
            s(field, "field")?,
            or(&field.get("before")?, "—"),
            or(&field.get("after")?, "—")
        ))
    })?
    .join(", "))
}

/// Port of `renderPipelineVersions` (`apps/desktop/src/main/mcpHost/render.ts:2197`).
pub fn render_pipeline_versions(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let history = map(&data.get("versions")?, |version| {
        let number = version.get("number")?;
        let by = version.get("createdByName")?;
        let notes = version.get("releaseNotes")?;
        let notes = if notes.is_null() {
            String::new()
        } else {
            format!("\n  Release notes:\n{}", indented(&notes, "  - ")?)
        };
        Ok(format!(
            "- {}{}{}{notes}",
            version_label(&number),
            if by.is_null() {
                String::new()
            } else {
                format!(" by {}", t(&by))
            },
            if number.strict_eq(&data.get("current")?) {
                " (current)"
            } else {
                ""
            }
        ))
    })?;
    let graph = data.get("graph")?;
    let graph = if graph.is_null() {
        Vec::new()
    } else {
        let shown = json!({
            "steps": graph.get("steps")?.to_value(),
            "routes": graph.get("routes")?.to_value(),
            "entryStepId": graph.get("entryStepId")?.to_value(),
            "entryRules": graph.get("entryRules")?.to_value(),
        });
        vec![
            String::new(),
            format!(
                "The graph of {} — pass it to pipeline_save to publish it as a new version:",
                version_label(&graph.get("number")?)
            ),
            json_text(&Js::of(&shown))?,
        ]
    };
    let diff = data.get("diff")?;
    if diff.is_null() {
        let mut lines = vec![
            "This pipeline has one version, so there is nothing to compare it with.".to_owned(),
            String::new(),
        ];
        lines.extend(history);
        lines.extend(graph);
        return Ok(lines.join("\n"));
    }
    let steps = map(&diff.get("steps")?, |step| {
        let change = step.get("change")?;
        Ok(if change.is_str("changed") {
            format!(
                "- {}: {}",
                s(step, "name")?,
                field_changes(&step.get("fields")?)?
            )
        } else {
            format!("- {}: {}", s(step, "name")?, t(&change))
        })
    })?;
    let routes = map(&diff.get("routes")?, |route| {
        Ok(format!(
            "- {} · {}: {} — {}",
            s(route, "fromStepName")?,
            s(route, "resultKey")?,
            s(route, "change")?,
            field_changes(&route.get("fields")?)?
        ))
    })?;
    let mut lines = vec![
        format!(
            "{} → {}",
            version_label(&diff.get("from")?),
            version_label(&diff.get("to")?)
        ),
        String::new(),
        if steps.is_empty() {
            "No step changed."
        } else {
            "Steps:"
        }
        .to_owned(),
    ];
    lines.extend(steps);
    lines.push(String::new());
    lines.push(
        if routes.is_empty() {
            "No route changed."
        } else {
            "Routes:"
        }
        .to_owned(),
    );
    lines.extend(routes);
    let rules = diff.get("entryRules")?;
    if !rules.is_null() {
        lines.push(String::new());
        lines.push(format!(
            "Entry rules: {} → {}",
            s(&rules, "before")?,
            s(&rules, "after")?
        ));
    }
    lines.push(String::new());
    lines.push("Every version:".into());
    lines.extend(history);
    lines.extend(graph);
    Ok(lines.join("\n"))
}

/// Port of `renderStepItemsMoved` (`apps/desktop/src/main/mcpHost/render.ts:2253`).
pub fn render_step_items_moved(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(format!("Nothing moved: {}", t(&problem)));
    }
    let mut left = Vec::new();
    for (key, words) in [
        ("archived", "archived — restore them from the Archive first"),
        (
            "running",
            "with an agent working on them — move those one at a time, deciding about the run",
        ),
        (
            "otherVersion",
            "finishing on an older version of this pipeline, which has no such step — they can only move to a step their own version has",
        ),
    ] {
        let n = data.get(key)?;
        if !is_n(&n, 0.0) {
            left.push(format!("- {} {words}", t(&n)));
        }
    }
    let moved = format!(
        "{} item(s) moved, each with a note in its thread saying why.",
        s(&data, "moved")?
    );
    if left.is_empty() {
        return Ok(moved);
    }
    let mut lines = vec![moved, "Left where they were:".to_owned()];
    lines.extend(left);
    Ok(lines.join("\n"))
}

/// Port of `renderSettingsWritten` (`apps/desktop/src/main/mcpHost/render.ts:2266`).
pub fn render_settings_written(data: Value) -> Result<String, String> {
    Ok(format!(
        "Settings written. Every preference, as it now stands:\n{}",
        settings_text(&Js::of(&data))?
    ))
}

/// Port of `renderGuardsWritten` (`apps/desktop/src/main/mcpHost/render.ts:2273`).
pub fn render_guards_written(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "saved")? {
        let mut lines = vec!["Guardrails not written — nothing has changed.".to_owned()];
        lines.extend(map(&data.get("problems")?, |p| Ok(format!("- {}", t(p))))?);
        lines.push(format!(
            "Every limit, as it still stands:\n{}",
            guards_text(&data.get("guards")?)?
        ));
        return Ok(lines.join("\n"));
    }
    Ok(format!(
        "Guardrails written. Every limit, as it now stands:\n{}",
        guards_text(&data.get("guards")?)?
    ))
}

/// Port of `renderAgentSaved` (`apps/desktop/src/main/mcpHost/render.ts:2290`).
pub fn render_agent_saved(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let agent = data.get("agent")?;
    if agent.is_null() {
        return Ok(raw_or(&data.get("problem")?, "Nothing was saved."));
    }
    let model = agent.get("model")?;
    let model = if model.is_null() {
        "the provider's own default model".to_owned()
    } else {
        t(&model)
    };
    let steps = agent.get("steps")?;
    let staffed = if empty(&steps)? {
        "No pipeline step names this agent yet, so nothing dispatches to it until one does (pipeline_save, with its id as a step's `agentId`).".to_owned()
    } else {
        let named = map(&steps, |step| {
            let version = step.get("version")?;
            let version = if version.is_nullish() {
                String::new()
            } else {
                format!(", v{}, which unfinished items still run on", t(&version))
            };
            Ok(format!(
                "\"{}\" ({}{version})",
                s(step, "stepName")?,
                s(step, "pipelineName")?
            ))
        })?;
        format!("Named by {}.", named.join(", "))
    };
    let mut lines = vec![
        format!(
            "Saved {} (id: {}) — kind `{}`, running on {} with {model}{}.",
            s(&agent, "name")?,
            s(&agent, "id")?,
            s(&agent, "role")?,
            s(&agent, "provider")?,
            if yes(&agent, "enabled")? {
                ""
            } else {
                ", disabled"
            }
        ),
        staffed,
    ];
    let warning = data.get("warning")?;
    if !warning.is_nullish() {
        lines.push(elem(&warning));
    }
    lines.push("The kind is fixed now — it is what a step's action is looked up by, so a later agent_save cannot change it.".into());
    lines.push("New instructions take effect on the next dispatch; a run already in flight keeps the prompt it started with.".into());
    let instructions = text(&agent.get("instructions")?, "split")?;
    let shipped = agent.get("defaultInstructions")?;
    let shipped = if shipped.is_undefined() {
        Value::Null
    } else {
        shipped.to_value()
    };
    let warnings = machine_specific::instructions_machine_specific_warnings(instructions, shipped)?;
    Ok(Value::from(
        lines.join("\n") + &machine_specific_text(&Js::of(&warnings), "the agent's instructions")?,
    ))
}

/// Port of `renderProjectWritten` (`apps/desktop/src/main/mcpHost/render.ts:2337`).
pub fn render_project_written(data: Value, done: String) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "ok")? {
        return refused(&data, "Nothing changed", "EO refused.");
    }
    if data.get("project")?.is_undefined() {
        return Ok(format!(
            "{done}. EO returned no project to read back — call projects_list to see where it stands."
        ));
    }
    let project = data.destructure("project")?;
    let ids = project.get("repositoryIds")?;
    let repositories = if empty(&ids)? {
        "It spans no repositories yet, so nothing on it can be worked.".to_owned()
    } else {
        format!(
            "It spans {} repository(s): {}.",
            t(&ids.get("length")?),
            join(&ids, ", ")?
        )
    };
    Ok(format!(
        "{done}. {} (id: {}, key prefix: {}) — {} ticket(s).\n{repositories}",
        s(&project, "name")?,
        s(&project, "id")?,
        s(&project, "keyPrefix")?,
        s(&project, "itemCount")?
    ))
}

/// Port of `renderRepositoryCreated` (`apps/desktop/src/main/mcpHost/render.ts:2355`).
pub fn render_repository_created(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if !yes(&data, "ok")?
        || data.get("repository")?.is_undefined()
        || data.get("project")?.is_undefined()
    {
        return refused(&data, "Nothing was attached", "EO refused.");
    }
    let adopted = or_value(data.get("adoptedItems")?, json!(0));
    let adopted = if is_n(&adopted, 0.0) {
        String::new()
    } else {
        format!(
            " {} ticket(s) written before any repository existed now belong to it.",
            s(&data, "adoptedItems")?
        )
    };
    let project = data.get("project")?;
    let joined = if yes(&project, "created")? {
        format!(
            "There was no project to join, so EO made \"{}\" for it, and that project is now the one the app window is showing.{adopted}",
            s(&project, "name")?
        )
    } else {
        format!(
            "It joined the project \"{}\". No project was made, and the app window has not moved.{adopted}",
            s(&project, "name")?
        )
    };
    Ok(format!(
        "Attached. {}\n{joined}",
        repository_line(&data.get("repository")?)?
    ))
}

/// One workspace, in a line.
fn workspace_line(workspace: &Js<'_>) -> R<String> {
    let problem = workspace.get("problem")?;
    let problem = if problem.is_null() {
        String::new()
    } else {
        format!(" — unavailable: {}", t(&problem))
    };
    Ok(format!(
        "{} · {} · {} · {} ticket(s){problem}",
        s(workspace, "kind")?,
        s(workspace, "label")?,
        s(workspace, "summary")?,
        s(workspace, "itemCount")?
    ))
}

/// Port of `renderWorkspaces` (`apps/desktop/src/main/mcpHost/render.ts:2393`).
pub fn render_workspaces(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let workspaces = data.get("workspaces")?;
    if empty(&workspaces)? {
        return Ok("This project has no workspaces, so every step on it runs with no disk at all. workspace_create attaches one.".into());
    }
    Ok(map(&workspaces, workspace_line)?.join("\n"))
}

/// `!data.ok || data[key] === undefined ? refusal : `${verb} ${line(data[key])}``.
fn written(
    data: Value,
    key: &str,
    lead: &str,
    verb: &str,
    line: fn(&Js<'_>) -> R<String>,
) -> R<String> {
    let data = Js::of(&data);
    if !yes(&data, "ok")? || data.get(key)?.is_undefined() {
        return refused(&data, lead, "EO refused.");
    }
    Ok(format!("{verb} {}", line(&data.get(key)?)?))
}

/// Port of `renderWorkspaceCreated` (`apps/desktop/src/main/mcpHost/render.ts:2400`).
pub fn render_workspace_created(data: Value) -> Result<String, String> {
    written(
        data,
        "workspace",
        "Nothing was attached",
        "Attached.",
        workspace_line,
    )
}

/// Port of `renderWorkspaceUpdated` (`apps/desktop/src/main/mcpHost/render.ts:2405`).
pub fn render_workspace_updated(data: Value) -> Result<String, String> {
    written(
        data,
        "workspace",
        "Nothing changed",
        "Changed.",
        workspace_line,
    )
}

/// Port of `renderRepositoryUpdated` (`apps/desktop/src/main/mcpHost/render.ts:2410`).
pub fn render_repository_updated(data: Value) -> Result<String, String> {
    written(
        data,
        "repository",
        "Nothing changed",
        "Changed.",
        repository_line,
    )
}

/// Port of `renderJiraConnections` (`apps/desktop/src/main/mcpHost/render.ts:2425`).
pub fn render_jira_connections(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let lines = map(&data.get("connections")?, |c| {
        let named = if trim(&c.get("name")?)?.is_empty() {
            s(c, "baseUrl")?
        } else {
            s(c, "name")?
        };
        let email = c.get("email")?;
        let email = if email.is_null() {
            "no account email".to_owned()
        } else {
            t(&email)
        };
        let token = if yes(c, "credentialsConfigured")? {
            "a token is stored for it"
        } else {
            "**no token is stored for it** — jira_connection_save is what gives it one"
        };
        let count = c.get("projectCount")?;
        let used = if is_n(&count, 0.0) {
            "no repository mirrors through it yet".to_owned()
        } else {
            format!("{} repository(s) mirror through it", t(&count))
        };
        Ok(format!(
            "- {named} (id: {}) — {}, {}, {email}\n  {token}; {used}",
            s(c, "id")?,
            s(c, "baseUrl")?,
            s(c, "flavour")?
        ))
    })?;
    Ok(list(
        lines,
        "EO knows no Jira sites. jira_connection_save adds one — it stores a credential, so it is behind the destructive-operations switch.",
    ))
}

/// Port of `renderJiraCheck` (`apps/desktop/src/main/mcpHost/render.ts:2451`).
pub fn render_jira_check(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let head = if yes(&data, "ok")? {
        "Jira answered every check. This repository can mirror."
    } else {
        "This repository cannot mirror yet. The failed step below is the one to fix — the checks stop at the first failure."
    };
    let steps = map(&data.get("steps")?, |step| {
        Ok(format!(
            "- {} — {}: {}",
            if yes(step, "ok")? { "ok" } else { "**failed**" },
            s(step, "name")?,
            s(step, "detail")?
        ))
    })?;
    Ok(format!(
        "{head}\n\n{}",
        list(steps, "Nothing was checked at all.")
    ))
}

/// `Jira did not answer: ${data.problem}`, when Jira did not.
fn jira_problem(data: &Js<'_>) -> R<Option<String>> {
    let problem = data.get("problem")?;
    Ok((!problem.is_null()).then(|| format!("Jira did not answer: {}", t(&problem))))
}

/// Port of `renderJiraFields` (`apps/desktop/src/main/mcpHost/render.ts:2458`).
pub fn render_jira_fields(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if let Some(problem) = jira_problem(&data)? {
        return Ok(problem);
    }
    let lines = map(&data.get("fields")?, |field| {
        let values = field.get("allowedValues")?;
        let allowed = if empty(&values)? {
            String::new()
        } else {
            let listed = map(&values, |v| {
                Ok(format!("{} (id: {})", s(v, "value")?, s(v, "id")?))
            })?;
            format!("\n  allowed: {}", listed.join(", "))
        };
        Ok(format!(
            "- {} (id: {}, {}){}{allowed}",
            s(field, "name")?,
            s(field, "id")?,
            s(field, "schemaType")?,
            if yes(field, "required")? {
                " — **required**"
            } else {
                ""
            }
        ))
    })?;
    Ok(list(
        lines,
        "Jira listed no fields for that issue type here. Check the issue type exists in this project and that the account may create issues in it.",
    ))
}

/// Port of `renderJiraStatuses` (`apps/desktop/src/main/mcpHost/render.ts:2478`).
pub fn render_jira_statuses(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    if let Some(problem) = jira_problem(&data)? {
        return Ok(problem);
    }
    let lines = map(&data.get("statuses")?, |status| {
        Ok(format!("- {}", t(status)))
    })?;
    Ok(list(
        lines,
        "This project's workflow reported no statuses, so there is nothing to map an EO step onto.",
    ))
}

/// Port of `renderJiraOutbox` (`apps/desktop/src/main/mcpHost/render.ts:2487`).
pub fn render_jira_outbox(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let pending = data.get("pending")?;
    if is_n(&pending, 0.0) {
        return Ok("Nothing is waiting to reach Jira for this repository.".into());
    }
    let failing = data.get("failing")?;
    let failing = if is_n(&failing, 0.0) {
        "none of them has failed yet".to_owned()
    } else {
        format!(
            "{} of them {} failed at least once and {} being retried",
            t(&failing),
            one(&failing, "has", "have"),
            one(&failing, "is", "are")
        )
    };
    Ok(format!(
        "{} push(es) waiting for Jira, and {failing}. jira_test says whether the path itself is the problem.",
        t(&pending)
    ))
}

/// Port of `renderForgeDetection` (`apps/desktop/src/main/mcpHost/render.ts:2498`).
pub fn render_forge_detection(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let kind = or(
        &data.get("kind")?,
        "EO cannot tell — name it with repository_update (forgeKind) rather than letting EO guess",
    );
    let cli = if !yes(&data, "cliInstalled")? {
        "**not installed**"
    } else if yes(&data, "authenticated")? {
        "installed and signed in"
    } else {
        "**installed but not signed in**"
    };
    let mut lines = vec![
        format!(
            "- remote: {}",
            or(
                &data.get("remoteUrl")?,
                "none — EO found no remote to push to"
            )
        ),
        format!("- host: {}", or(&data.get("host")?, "unknown")),
        format!("- kind: {kind}"),
        format!("- CLI: {cli}"),
        format!(
            "- pull request template: {}",
            or(&data.get("templatePath")?, "none in this repository")
        ),
    ];
    let problem = data.get("problem")?;
    if !problem.is_null() {
        lines.push(String::new());
        lines.push(elem(&problem));
    }
    Ok(lines.join("\n"))
}

/// A comment's options as an agent reads them: answers apart from the person's buttons.
fn offered_lines(options: &Js<'_>, indent: &str) -> R<Vec<String>> {
    let answers = comment_options::answer_options(Some(options.to_value()))?;
    let actions = comment_options::action_options(Some(options.to_value()))?;
    let (answers, actions) = (Js::of(&answers), Js::of(&actions));
    let mut lines = Vec::new();
    if gt_n(&answers.get("length")?, 0.0) {
        lines.push(indent.trim_end().to_owned());
        lines.push(format!(
            "{indent}Offered answers: {}",
            join(&answers, " · ")?
        ));
    }
    if gt_n(&actions.get("length")?, 0.0) {
        lines.push(indent.trim_end().to_owned());
        let labels = map(&actions, |action| Ok(elem(&action.get("label")?)))?;
        lines.push(format!(
            "{indent}Buttons for the person: {}",
            labels.join(" · ")
        ));
    }
    Ok(lines)
}

/// Port of `renderUpdateConflict` (`apps/desktop/src/main/mcpHost/render.ts:2516`).
pub fn render_update_conflict(data: Value) -> Result<Value, String> {
    let data = Js::of(&data);
    let conflict = data.get("conflict")?;
    if conflict.is_null() {
        return Ok(raw_or(
            &data.get("problem")?,
            "There is no held template update for that pipeline.",
        ));
    }
    let side = |v: &Js<'_>| -> R<String> {
        if v.is_nullish() {
            Ok("absent".into())
        } else {
            json_text(v)
        }
    };
    let all_changes = conflict.get("changes")?;
    let conflicts = Js::owned(json!(
        keep(&all_changes, |c| Ok(c.get("changedBy")?.is_str("conflict")))?.len()
    ));
    let mut changes = Vec::new();
    for change in all_changes.array_for("flatMap", "changes")? {
        let change = Js::of(change);
        let by = change.get("changedBy")?;
        let tag = if by.is_str("conflict") {
            "conflict".to_owned()
        } else if by.is_str("same") {
            "both, the same".to_owned()
        } else {
            format!("{} only", t(&by))
        };
        changes.push(format!("- [{tag}] {}", s(&change, "description")?));
        changes.push(format!(
            "  base: {} · person: {} · template: {}",
            side(&change.get("base")?)?,
            side(&change.get("current")?)?,
            side(&change.get("template")?)?
        ));
    }
    let edits = map(&conflict.get("edits")?, |edit| {
        let by = edit.get("createdByName")?;
        let previous = edit.get("previousVersion")?;
        let since = if previous.is_null() {
            " — the first version, nothing before it to compare".to_owned()
        } else {
            let changed = edit.get("changes")?;
            if empty(&changed)? {
                format!(" — nothing in the graph changed from v{}", t(&previous))
            } else {
                format!(", from v{}: {}", t(&previous), join(&changed, "; ")?)
            }
        };
        Ok(format!(
            "- v{}{}, {}{since}",
            s(edit, "version")?,
            if by.is_null() {
                String::new()
            } else {
                format!(" by {}", t(&by))
            },
            date_iso(&edit.get("createdAt")?)?
        ))
    })?;
    let graph = |shown: &Js<'_>| -> R<String> {
        let pick = |v: &Js<'_>, keys: &[&str]| -> R<Value> {
            let mut out = Map::new();
            for key in keys {
                out.insert((*key).to_owned(), v.get(key)?.to_value());
            }
            Ok(Value::Object(out))
        };
        let steps = map(&shown.get("steps")?, |step| {
            pick(
                step,
                &[
                    "id",
                    "name",
                    "type",
                    "entryAction",
                    "ownerRole",
                    "agentId",
                    "isTerminal",
                    "inputs",
                    "watch",
                    "timeoutMs",
                    "results",
                ],
            )
        })?;
        let routes = map(&shown.get("routes")?, |route| {
            let mut out = pick(
                route,
                &["fromStepId", "resultKey", "target", "label", "tone"],
            )?;
            let limit = route.get("traversalLimit")?;
            if let (false, Some(out)) = (limit.is_nullish(), out.as_object_mut()) {
                out.insert("traversalLimit".into(), limit.to_value());
            }
            Ok(out)
        })?;
        let whole = json!({ "entryStepId": shown.get("entryStepId")?.to_value(), "steps": steps, "routes": routes });
        json_text(&Js::of(&whole))
    };
    let slug = s(&conflict, "templateSlug")?;
    let from = s(&conflict, "fromVersion")?;
    let to = s(&conflict, "toVersion")?;
    let mut lines = vec![
        format!(
            "\"{}\" (id: {}) holds the {} template's update ({slug}) from {from}, its base, to {to}. {}",
            s(&conflict, "pipelineName")?,
            s(&conflict, "pipelineId")?,
            s(&conflict, "templateTitle")?,
            "Nothing from it is applied until the person publishes a draft or keeps their pipeline."
        ),
        String::new(),
        "Release notes:".into(),
    ];
    let notes = conflict.get("releaseNotes")?;
    lines.push(if notes.is_str("") {
        "- (none)".to_owned()
    } else {
        indented(&notes, "- ")?
    });
    lines.push(String::new());
    lines.push(format!(
        "Every key somebody changed since the base, conflicts first ({} conflict{}):",
        t(&conflicts),
        one(&conflicts, "", "s")
    ));
    if changes.is_empty() {
        lines.push("- (none: the pipeline is the template's version already)".into());
    } else {
        lines.extend(changes);
    }
    let problems = conflict.get("problems")?;
    if !empty(&problems)? {
        lines.push(String::new());
        lines.push("The automatic merge would not be valid:".into());
        lines.extend(map(&problems, |p| Ok(format!("- {}", t(p))))?);
    }
    let taken = conflict.get("takenStepIds")?;
    if !empty(&taken)? {
        lines.push(String::new());
        lines.push(format!(
            "Step ids the template adds that another pipeline already holds: {}. {}",
            join(&taken, ", ")?,
            "A draft gives each a fresh id and says which it is in `templateStepIds` — `{ \"<template step id>\": \"<fresh id>\" }` — so the next template version still knows the step."
        ));
    }
    let linked = conflict.get("linkedSteps")?;
    if !empty(&linked)? {
        lines.push(String::new());
        lines.push("Steps of the template's other boards that this version routes to, by the ids they have here — a draft's routes into another board use these ids:".into());
        lines.extend(map(&linked, |step| {
            Ok(format!(
                "- {}: \"{}\" on {} ({}), the template's {}",
                s(step, "id")?,
                s(step, "name")?,
                s(step, "pipelineName")?,
                s(step, "pipelineId")?,
                s(step, "templateStepId")?
            ))
        })?);
    }
    lines.push(String::new());
    lines.push("The person's edits since the base, oldest first:".into());
    if edits.is_empty() {
        lines.push("- (none filed)".into());
    } else {
        lines.extend(edits);
    }
    lines.push(String::new());
    lines
        .push("The three graphs, in this pipeline's own step ids — a draft uses these ids:".into());
    lines.push(format!(
        "Base ({slug} {from}): {}",
        graph(&conflict.get("base")?)?
    ));
    lines.push(format!(
        "The person's pipeline now: {}",
        graph(&conflict.get("current")?)?
    ));
    lines.push(format!(
        "Template {to}: {}",
        graph(&conflict.get("template")?)?
    ));
    Ok(Value::from(lines.join("\n")))
}

/// Port of `agentJobTrigger` (`apps/desktop/src/main/mcpHost/render.ts:2601`).
pub fn agent_job_trigger(trigger: Value) -> Result<Value, String> {
    let js = Js::of(&trigger);
    let kind = js.get("kind")?;
    if !kind.is_str("webhook") {
        return Ok(trigger);
    }
    Ok(json!({
        "kind": kind.to_value(),
        "path": js.get("path")?.to_value(),
        "mapping": js.get("mapping")?.to_value(),
    }))
}

/// Port of `agentJob` (`apps/desktop/src/main/mcpHost/render.ts:2606`).
pub fn agent_job(job: Value) -> Result<Value, String> {
    let js = Js::of(&job);
    let mut out = spread(&js);
    let trigger = agent_job_trigger(js.get("trigger")?.to_value())?;
    out.insert("trigger".into(), trigger);
    Ok(Value::Object(out))
}

fn agent_trigger_line(trigger: &Js<'_>) -> R<String> {
    let kind = trigger.get("kind")?;
    Ok(if kind.is_str("manual") {
        "manual — fires when somebody presses Run now".into()
    } else if kind.is_str("schedule") {
        format!(
            "schedule — {}, in {}, run late within {} minute(s) of a missed time",
            jobs::describe_job_trigger(trigger.to_value())?,
            s(trigger, "timeZone")?,
            s(trigger, "catchUpWithinMinutes")?
        )
    } else if kind.is_str("watch") {
        format!(
            "watch — module {} checked every {} minute(s){}, inputs {}",
            s(trigger, "moduleId")?,
            s(trigger, "everyMinutes")?,
            if yes(trigger, "waitWhileOpen")? {
                ", held while an item it filed is unfinished"
            } else {
                ""
            },
            json_text(&trigger.get("inputs")?)?
        )
    } else if kind.is_str("webhook") {
        format!(
            "webhook — events arrive at {WEBHOOK_PATH_PREFIX}{}; its signing secret is never in a tool's answer, and a person reads it on the Job page",
            s(trigger, "path")?
        )
    } else if kind.is_str("from-discussion") {
        "from a conversation".into()
    } else {
        "undefined".into()
    })
}

/// The repository a job names, or what naming none means.
fn job_repository_line(job: &Js<'_>) -> R<String> {
    let id = job.get("workspaceId")?;
    if id.is_null() {
        return Ok("none named — the project's only repository, if it has exactly one".into());
    }
    let name = job.get("workspaceName")?;
    Ok(if name.is_null() {
        format!("{}, which is no longer on the project", t(&id))
    } else {
        format!("\"{}\" (id: {})", t(&name), t(&id))
    })
}

fn job_lines(job: &Js<'_>) -> R<Vec<String>> {
    let paused = job.get("pausedAt")?;
    let status = if paused.is_null() {
        "active".to_owned()
    } else {
        let reason = job.get("pausedReason")?;
        let reason = if reason.is_null() {
            String::new()
        } else {
            format!("({}) ", t(&reason))
        };
        format!("paused {reason}since {}", stamp(&paused))
    };
    let template = job.get("template")?;
    let template = if template.is_null() {
        "none".to_owned()
    } else {
        format!(
            "{} titled \"{}\"",
            s(&template, "type")?,
            s(&template, "title")?
        )
    };
    let at = |key: &str, none: &str| -> R<String> {
        let v = job.get(key)?;
        Ok(if v.is_null() {
            none.to_owned()
        } else {
            stamp(&v)
        })
    };
    let last_status = job.get("lastStatus")?;
    let budget = job.get("budgetPerOccurrenceCents")?;
    let per_hour = job.get("maxItemsPerHour")?;
    Ok(vec![
        format!(
            "- \"{}\" (id: {}) — {status}",
            s(job, "name")?,
            s(job, "id")?
        ),
        format!("  - trigger: {}", agent_trigger_line(&job.get("trigger")?)?),
        format!(
            "  - files on pipeline {}, template {template}, runs on the {}",
            or(&job.get("pipelineId")?, "none"),
            if job.get("runsOn")?.is_str("server") {
                "organisation server"
            } else {
                "desktop"
            }
        ),
        format!(
            "  - files its items on repository {}",
            job_repository_line(job)?
        ),
        format!(
            "  - next run {}, last run {}{}",
            at("nextRunAt", "none")?,
            at("lastRunAt", "never")?,
            if last_status.is_null() {
                String::new()
            } else {
                format!(" ({})", t(&last_status))
            }
        ),
        format!(
            "  - budget per occurrence {}, at most {} item(s) an hour",
            if budget.is_null() {
                "none".to_owned()
            } else {
                money(&budget)
            },
            if per_hour.is_null() {
                "any number of".to_owned()
            } else {
                t(&per_hour)
            }
        ),
    ])
}

/// Port of `renderJobs` (`apps/desktop/src/main/mcpHost/render.ts:2650`).
pub fn render_jobs(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let all = data.get("jobs")?;
    if empty(&all)? {
        return Ok("No jobs on this project.".into());
    }
    let mut lines = Vec::new();
    for job in all.array_for("flatMap", "jobs")? {
        lines.extend(job_lines(&Js::of(job))?);
    }
    Ok(lines.join("\n"))
}

fn occurrence_line(occurrence: &Js<'_>) -> R<String> {
    let key = occurrence.get("itemKey")?;
    let item = if key.is_null() {
        String::new()
    } else {
        let title = occurrence.get("itemTitle")?;
        let title = if title.is_null() {
            String::new()
        } else {
            format!(" \"{}\"", t(&title))
        };
        format!(", filed {}{title}", t(&key))
    };
    let reason = occurrence.get("reason")?;
    let reason = if reason.is_null() {
        String::new()
    } else {
        format!(" — {}", t(&reason))
    };
    Ok(format!(
        "- {} {}{item}, cost {}{reason}",
        stamp(&occurrence.get("dueAt")?),
        s(occurrence, "status")?,
        money(&occurrence.get("costCents")?)
    ))
}

fn watch_check_line(check: &Js<'_>) -> R<String> {
    let took = math_round(
        (check.get("endedAt")?.to_number() - check.get("startedAt")?.to_number()) / 1000.0,
    );
    let seconds = if took > 0.0 || took.is_nan() {
        took
    } else {
        0.0
    };
    let filed_items = check.get("filedItems")?;
    let filed = if empty(&filed_items)? {
        String::new()
    } else {
        let keys = map(&filed_items, |item| {
            let key = item.get("key")?;
            Ok(if key.is_nullish() {
                format!("{} (deleted)", s(item, "id")?)
            } else {
                t(&key)
            })
        })?;
        format!(", filed {}", keys.join(", "))
    };
    let detail = trim(&check.get("detail")?)?;
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(" — {detail}")
    };
    Ok(format!(
        "- {} answered {} after {}s, {} finding(s){filed}{detail}",
        stamp(&check.get("startedAt")?),
        s(check, "answer")?,
        number_to_string(seconds),
        s(check, "findingCount")?
    ))
}

/// Port of `renderJob` (`apps/desktop/src/main/mcpHost/render.ts:2667`).
pub fn render_job(data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let job = data.get("job")?;
    if job.is_null() {
        return Ok("No job with that id is on the Jobs list: it has been deleted, it never existed, or it is a conversation's job, which jobs_list does not show either.".into());
    }
    let occurrences = data.get("occurrences")?;
    let mut history = if empty(&occurrences)? {
        vec!["No occurrences yet.".to_owned()]
    } else {
        let mut lines = vec!["Occurrences, newest first:".to_owned()];
        lines.extend(map(&occurrences, occurrence_line)?);
        lines
    };
    let checks = if !job.get("trigger")?.get("kind")?.is_str("watch") {
        Vec::new()
    } else {
        let all = or_value(data.get("checks")?, json!([]));
        if empty(&all)? {
            vec!["No checks yet.".to_owned()]
        } else {
            let mut lines = vec!["Newest checks, newest first:".to_owned()];
            lines.extend(map(&data.get("checks")?, watch_check_line)?);
            lines
        }
    };
    let mut lines = job_lines(&job)?;
    lines.append(&mut history);
    lines.extend(checks);
    Ok(lines.join("\n"))
}

/// Port of `renderJobSaved` (`apps/desktop/src/main/mcpHost/render.ts:2676`).
pub fn render_job_saved(verb: String, data: Value) -> Result<String, String> {
    let data = Js::of(&data);
    let job = data.get("job")?;
    if job.is_null() {
        return Ok(format!("Nothing was {verb}."));
    }
    let notice = data.get("notice")?;
    let notice = if notice.is_nullish() {
        String::new()
    } else {
        format!("\nNot checked: {}", t(&notice))
    };
    let mut chars = verb.chars();
    let head = match chars.next() {
        None => {
            return Err(
                "TypeError: Cannot read properties of undefined (reading 'toUpperCase')".into(),
            );
        }
        Some(c) if u32::from(c) > 0xFFFF => c.to_string(),
        Some(c) => c.to_uppercase().collect(),
    };
    Ok(format!(
        "{head}{} \"{}\".\n{}{notice}",
        chars.as_str(),
        s(&job, "name")?,
        job_lines(&job)?.join("\n")
    ))
}

// ── guides.ts bodies ────────────────────────────────────────────────

/// `ORIENT`, as `guides.ts` writes it (a template literal: `\`` and `\\` are escapes).
const ORIENT: &str = r#"# What EO is, in the terms its tools use

EO drives a feature request to a ready-to-merge pull request by dispatching
role-based coding agents against a dependency-ordered ticket graph. You are
not one of those agents. You are where the person at the keyboard is, and
these tools do what they can do.

## The nouns

- **Project** — a group of work, spanning one or more repositories. Most
  tools act on the project the app window is showing; the listing tools take
  an optional \`projectId\` to read another without switching the window.
- **Pipeline** — an ordered set of **steps** belonging to a project.
- **Step** — a named *responsibility*, not a status. It is owned by an agent
  role, by a person, or by a built-in.
- **Route** — an edge. \`(from step, result key) → target\`. This is what
  decides where a ticket goes next, and it is data, not code.
- **Ticket** — \`feature\`, \`story\` or \`bug\`. A feature is a container and
  sits on no pipeline; its stories do the work.
- **Run** — one execution of a step against a ticket. Its transcript is in
  \`run_events\`, readable a page at a time with \`run_events\`.
- **Comment** — the only communication channel there is.

## What will refuse you, and why

- **You cannot move a ticket directly.** Only the engine writes where a
  ticket sits, by looking a result key up in a route. \`ticket_move\` asks
  for a manual transition; it does not write state.
- **You hand work over, you do not type it in.** There is no tool that
  makes a ticket from a title. \`work_submit_plan\` takes a decomposition
  you have already agreed with someone — an understanding, the decisions
  settled, and stories with acceptance criteria — and \`work_submit_ticket\`
  takes a single bug or story. Both go through the same validation EO's
  own system agent does, so agree the work first and submit the result.
- **A refusal is an answer.** Move, hold and resume return "no, and here is
  why" on a *successful* call — nearly always because an agent is working on
  the ticket. Read the reason. Never retry the same call unchanged.
- **Needs-attention is derived.** Nothing sets it; it follows from an open
  mention. Answer the comment and it clears.

## Asking for less

Every read tool takes \`fields\`, and every read tool with a main list —
\`tickets\` on \`tickets_list\`, \`events\` on \`run_events\`, and so on; its
description names it — also takes \`where\`, \`sort\`, \`limit\` and
\`offset\`. EO applies them to the answer itself, so they mean the same on
every tool.

- **\`fields\`** — dot paths into the answer, kept through lists:
  \`["tickets.key", "tickets.stepName"]\` answers two properties per ticket. A
  path that matches nothing is named in the summary, not refused.
- **\`where\`** — an array of \`{ "path", "op", "value" }\`, every one of which
  a list element must meet. Paths are relative to one element (\`stepName\`,
  not \`tickets.stepName\`). \`op\` is one of \`eq\`, \`ne\`, \`in\` (value is an
  array), \`contains\` (case-insensitive on text, membership on an array),
  \`gt\`, \`gte\`, \`lt\`, \`lte\` (numbers, or text — ISO dates order correctly)
  and \`exists\` (present and not null; \`"value": false\` for the opposite).
- **\`sort\`** — \`{ "path", "direction": "asc" | "desc" }\` on the list.
  Elements without the field come last.
- **\`limit\`** (at most 1,000) and **\`offset\`** — one page of the list.

An answer narrowed by any of these comes back as a one-line summary followed
by compact JSON, and its data carries \`total\` (how many matched),
\`returned\` and \`nextOffset\` (null on the last page). Filtering happens
before paging, so \`total\` counts every match.

An answer nobody narrowed is sent as the tool wrote it — unless it would run
past 40,000 characters, when EO sends its first page instead and says how
many there are. Treat that as a cue to ask again with \`where\`, \`fields\`
or \`limit\`, not as the whole answer.

\`tickets_list\` and \`tickets_list_archived\` also take filters EO applies in
its own query, before it builds the answer — so on a large project they are
the cheaper way to ask, and \`where\` can narrow what they return further:
\`stepId\` or \`stepName\`, \`pipelineId\`, \`type\`, \`parentKey\` (the
tickets filed under one feature), \`keys\` (a list), \`text\` (in the title,
whatever the case), \`createdSince\` and \`updatedSince\` (epoch
milliseconds), and on the live list \`atTerminalStep\`.

## Naming a ticket

Every tool that takes a ticket's id — \`ticket_get\`, \`comment_post\`,
\`ticket_update\`, \`ticket_move\`, \`ticket_hold\`, \`ticket_delete\` and the
rest, under either name — takes its key as well: \`EO-486\` names the same
ticket as its UUID. The key is read through the project whose prefix it
carries. There is no need to read \`tickets_list\` to turn a key into an id; a
key that names nothing is refused, naming it, and nothing is changed.

## Reading part of a ticket

\`ticket_get\` answers with the whole ticket: its fields, every comment,
every run and every move. On a long-lived ticket that is most of what you
did not need. \`include\` names the parts you do — any of \`ticket\`,
\`comments\`, \`runs\`, \`transitions\`, \`dependsOn\` and \`decision\` — and
the rest are not read at all. \`commentsLimit\` keeps the newest comments,
\`commentsSince\` those posted since a moment in epoch milliseconds, and
\`pinnedOnly\` the ones somebody marked as settled; \`runsLimit\` keeps the
newest runs; each narrows its part only when that part is included.
\`include: ["ticket", "comments"]\` with \`pinnedOnly: true\` is what a
ticket is and what was settled about it.

## Timing and spend across runs

\`runs_list\` reads runs across every ticket, newest first: each one's ticket
key, action, backend, model, status, start and end, \`durationMs\`, tokens in
and out, cache reads and writes, cost, turns and their scope, attempt,
thread, interruption and, on a review, its \`verdict\`. \`runs_summary\` adds
the same runs up by \`groupBy\` — \`item\`, \`action\`, \`backend\` or \`day\` —
with the count, \`activeMinutes\` (the runs' durations summed),
\`elapsedMinutes\` (first start to last end), tokens, \`costCents\` and, for
reviews, \`rejections\`; \`overall\` is every run matched. Both filter in EO's
own query by \`itemId\` (a key works), \`projectId\`, \`action\`, \`backend\`,
\`status\`, \`threadId\`, \`startedSince\` and \`startedUntil\` (epoch
milliseconds), and \`where\` narrows the list or the groups further. EO's
own short model calls, such as memory upkeep, are there too, as the action
\`side_call:<purpose>\`, so what they cost adds up with the runs; a side call
made by forking a thread (a learning review, a suggested reply) also says
how the fork was made, \`forkMode\` \`prediction\` or \`plain\` — or \`sample\`, a
suggested reply made with one \`thread/sample\` and no fork's turn — and
\`forkFallbackReason\`, why the preferred way was not used. Sum a list's
\`costMicrocents\`, not its \`costCents\`: a side call costs a fraction of a
cent. This is the way to ask how long review took or what a week cost —
there is no need to read EO's database.

## What EO has learned

\`memories_search\` reads memory — what agents and people wrote down for the
next run to know — across every project and workspace scope, newest first.
Each entry has its \`id\`, \`scope\` with its \`name\`, \`body\`, \`source\` (a
person, or a run with its \`runId\` and ticket key), \`extracted\`, \`state\`
(\`active\`, \`retired\` or \`consolidated\`) and \`retiredReason\`,
\`consolidationId\`, \`contradictsRepositoryFile\`, \`replacesId\` (the
version an edit of it replaced), \`supersededIds\` (the entries an agent's
note named as the ones it corrects or repeats, retired as \`superseded\`),
\`createdAt\` and \`updatedAt\`. \`query\` is approximate search over the bodies: "windo" finds
Windows, "rerun" finds reruns, and a word spelt a letter off still matches;
matches come best first by bm25, each with a \`score\`. Filter in EO's own
query by \`scopeKind\`, \`scopeId\`, \`scopeName\`, \`projectId\`, \`sourceKind\`,
\`runId\`, \`itemId\` (a key works), \`extracted\`, \`state\`,
\`contradictsRepositoryFile\`, \`createdSince\`, \`createdUntil\`,
\`updatedSince\` and \`updatedUntil\`. Retired entries are included unless
\`state\` says otherwise; \`state: "active"\` is what runs are given now.
\`memory_get\` reads one entry with every version its edits replaced, the
entries it superseded, and the consolidations that wrote or retired it; \`memory_consolidations_list\` reads
all of a scope's consolidations with how many entries each \`replacedCount\`
and \`producedCount\`, and whether it was \`restored\`. This is how to see what
EO knows — there is no need to read EO's database.

The memory panel's actions are tools too, under its rules. \`memory_add\`
writes an entry to a \`scope\` (\`kind\` project or workspace, and its
\`id\`); \`memory_edit\` gives an active entry a new \`body\`, retiring
the old version and writing a new entry that names it as \`replacesId\`.
A body is at most 4,000 characters, as in the panel. Either way the entry is a person's,
so consolidation never rewrites it. \`memory_retire\` takes an entry out of
what runs are given and \`memory_restore\` puts it back;
\`memory_consolidation_restore\` undoes one consolidation, making what it
replaced active again and retiring what it produced. Nothing is deleted
by any of them. Each answers with the entry, or the entries, as they now
stand — or with the sentence saying why nothing changed: no entry, scope
or consolidation has that id, the body is too long, or the
organisation's record holding the project could not be reached. On a
project the record holds, every write goes to the record, as the panel's
do.

## Where to start

\`projects_list\`, then \`tickets_list\`, then \`ticket_get\` on anything that
looks stuck. \`inbox_list\` is the fastest read of whether anything is
waiting on a person."#;

/// `SUBMIT_WORK`, as `guides.ts` writes it (a template literal: `\`` and `\\` are escapes).
const SUBMIT_WORK: &str = r#"# Handing work over to EO

There is no tool that makes a ticket from a title: work typed straight
into a column has been thought about by nothing. What you hand over is
work you have already agreed with the person you are working with, and
it goes through the same validation EO's own system agent does. Agree
it first, then submit the result.

## Which of the two

- **\`work_submit_plan\`** — a capability big enough to need decomposing.
  It creates a feature with its stories under it, on a pipeline. Send
  \`understanding\` — what the work is, in your words, pinned on the
  feature and read by every agent downstream instead of your
  conversation — the \`decisions\` you settled, and the stories.
- **\`work_submit_ticket\`** — one bug somebody hit, or one story added to
  work that already exists. \`parent\` is an existing *feature's* key, and
  leaving it out is ordinary: standalone work is still work.

A feature holding one story is a container holding one thing. If the
work is one ticket, send one ticket.

## Dependencies are spelled differently in the two

- In \`work_submit_plan\`, \`depends_on\` holds **indices into your own
  stories array** — those stories do not exist yet, so their position is
  the only way they can name each other.
- In \`work_submit_ticket\`, \`dependsOn\` holds **keys of tickets that
  already exist** — \`KAN-14\`. You are attaching to a graph that is
  already there, and a key naming nothing is refused.

Either way, use it for real ordering only: a story that merely touches
related code is not a dependency.

## Leave \`wait\` out unless the person asked for something else

A bare index or key, without \`wait\`, holds the dependent until that
work **finishes** — reaches its pipeline's terminal step — which is what
a dependency almost always means. On a pipeline that merges pull
requests, finishing comes *after the merge*: a chain of dependent
stories runs one merge at a time, each waiting for the one before it to
be merged. Leave \`wait\` out unless the person asked for something
else. When they did — "start once KAN-14 reaches Review", "link it but
don't wait" — use the object form instead of the bare entry.
\`wait: "reached"\` with a \`step\` is how a dependent starts earlier:
\`{ item: "KAN-14", wait: "reached", step: "Review" }\` starts it once
KAN-14 reaches Review, before anything is merged.

\`\`\`
addDependsOn: [
  "KAN-12",
  { item: "KAN-14", wait: "reached", step: "Review" },
  { item: "KAN-15", wait: "none" }
]
\`\`\`

\`{ story: 0, wait: "reached", step: "Review" }\` in a plan's
\`depends_on\`, and \`{ item: … }\` in \`work_submit_ticket\`'s \`dependsOn\`.
\`reached\` waits until that work first arrives at that step of
its own pipeline (or finishes); \`step\` is the step's name, goes with
\`reached\` only, and cannot be the step where that pipeline finishes —
that is \`finished\`. \`none\` keeps the link and never holds anything.
A step the pipeline does not have is refused with the names it does.

Dependencies can be changed after filing, with \`item_update\`:
\`addDependsOn\` names tickets it is to wait for from now on and
\`removeDependsOn\` ones it is to stop waiting for, by key. So a ticket
that turns out to need work filed after it — a release waiting on the
stories that go into it — is changed in place, not filed again.
\`updateDependsOn\` changes the rule of a dependency it already has,
in the object form above; \`addDependsOn\` on one it already has is
refused. The change is refused whole, naming the tickets, if any part
of it cannot be made, a cycle included.

## Acceptance criteria are what gets checked

A story needs at least one, and each has to be checkable by someone who
did not write the story — because when the implementer says it is done,
EO does not take its word for it. The criteria are read against the diff
one at a time, and one that is not met blocks the story. "Works
correctly" is not something anyone else can check. "Returns 429 after
100 requests in a minute" is.

A **bug** is not required to declare any — its four repro fields are its
bar — but it keeps the ones you send, and a bug that declares none stops
in front of a person before it can be reviewed: EO refuses to review a
ticket it has nothing to check against, rather than let a reviewer
improvise a list nobody agreed to. If the person you are working with
said what "fixed" looks like, send it as \`acceptanceCriteria\` rather
than leaving it in your conversation, which EO cannot read.

## \`touches\` is a collision lever, not a summary

Repository-relative paths the story will change — \`src/limiter.ts\`, or
\`src/\` for a whole directory. EO compares these entries against each
other and serialises stories that overlap, so two agents never edit the
same file at once. Prose can never match anything, in a field that looks
like a safety feature — so in a plan an entry with a space in it is
rejected outright.

## \`priority\` is what gets picked first

An integer, 0 or more, and the scheduler picks the highest first: 0 is
Normal, 1 High, 2 Urgent, and anything above that is higher still. Left
out, a ticket is 0. On \`work_submit_plan\` the plan's own \`priority\` is
the feature's and each story carries its own — a story does not inherit
the feature's, so one sent without it is 0 however urgent the feature is.
A negative or fractional priority is refused, and on a plan that refuses
the whole plan. Set it when the person said the work is urgent, rather
than filing at 0 and changing it after with \`ticket_update\`.

## A bug filed this way never meets intake

Inside EO a bug is questioned until it is complete. Arriving here it
reaches the board directly, so \`work_submit_ticket\` demands all four and
names whichever are missing when it refuses:

- **\`stepsToReproduce\`** — how to make it happen, in steps someone else
  can follow.
- **\`expected\`** — what should have happened.
- **\`actual\`** — what happens instead.
- **\`environment\`** — where: OS, browser, version, whatever is
  load-bearing.

Do not invent one to get past the refusal. Ask the person who saw it.

## Where the work lands

- **Pipeline** — \`pipeline\` is a name; read the ones that exist from
  \`pipelines_list\`. Omitted, a project with one pipeline uses it and a
  project with several refuses and lists them. **A name the project does
  not have is refused, not guessed at**: work put somewhere other than
  where it was sent, and reported as a success, is the worst shape a
  failure can take.
- **Repository** — nothing to decide on a project with one. Over several,
  name it in \`repository\`, per story in a plan. A ticket filed under a
  parent feature takes that feature's repository *only when that feature
  has one*, and a feature made by \`work_submit_plan\` has none — so under
  one of those the ordinary rule still holds, and a project spanning
  several repositories refuses a ticket that names no repository. A name
  that is not on the project is refused for the reason above: the wrong
  repository is a branch and a pull request in the wrong place.
- **Project** — whichever the window is showing, unless you pass
  \`projectId\`.

Both tools succeed and answer \`created: false\` with a \`problem\` when the
work cannot be built — a dependency that is not there, a cycle once the
\`touches\` overlaps are merged in, a parent that is not a feature. Read
it, fix the submission, send it again.

## Write \`understanding\` for the agents, not for the person

\`understanding\` is pinned on the feature, and it is what every agent
downstream reads *instead of* your conversation. They cannot see what you
and the person discussed: this paragraph is the whole of it, as far as
they are concerned.

So write it for them. What is being built and why it matters, in enough
detail that somebody picking up one story understands what the rest of
the work is for — not a summary of who said what, and not a restatement
of the title.

\`decisions\` are the questions you settled that would otherwise be asked
again: "ten requests a second, settable per repository". They are pinned
too, and they are binding on everything that comes after. A decision left
out is one an implementer will make differently, in good faith.

## After it lands

The stories go to where their pipeline says work enters, and the
scheduler picks them up in dependency order — so the first thing to
happen may be nothing visible, if what you sent has to wait.

- \`tickets_list\` shows where each one is and who is on it.
- \`inbox_list\` shows anything that has come back with a question. An
  agent that needs a decision posts a comment and **ends its run**, so a
  full inbox is not a pile of notices — it is the reason the board is
  still.
- \`comment_post\`, with \`parentId\` set to the comment that asked, is how
  you answer one and let the parked run resume.
- The \`eo_unblock\` guide covers the rest of that ground."#;

/// `CHANGE_PIPELINE`, as `guides.ts` writes it (a template literal: `\`` and `\\` are escapes).
const CHANGE_PIPELINE: &str = r#"# Changing a pipeline without breaking it

The pipeline graph is data: steps and the routes between them. Inserting a
step and wiring what flows into and out of it takes no code. It also takes
no code to delete half a workflow by accident, which is what this is about.

## Read it first

\`pipeline_get\` returns the whole graph — every step, every route, and which
step work enters at. There is no per-step edit and no partial save, so this
is not optional: it is the only way to know what you are about to replace.

## The one trap

**\`pipeline_save\` publishes the whole graph.** What you send replaces what
is there. A step you leave out is a step you deleted, along with the routes
that mentioned it and the secrets scoped to it. Always start from
\`pipeline_get\` and send it back modified — never assemble a graph from
scratch unless you intend to replace everything.

## What the fields mean

- **\`entryStepId\`** — where work enters. Exactly one, and position orders
  the display and nothing else.
- **\`isTerminal\`** — the engine stops here. A pipeline with no reachable
  terminal step is work that never finishes.
- **\`type\`** — \`agent\` (an agent does it), \`user\` (a person does it), or
  \`builtin\` / a module (EO does it).
- **\`agentId\`** — the agent an agent step runs, by id: that agent and no
  other. Read the agents with \`agents_list\`; the step's action must be one
  of its agent's kind's actions, and a step whose agent is disabled,
  archived or deleted does not dispatch.
- **Routes** — \`(fromStepId, resultKey) → target\`. The **result key** must
  be one the step's agent actually returns; a key nothing produces is a
  route never taken, and a result nothing routes parks the ticket and ends
  the run. \`target\` is another step's id, or one of two sentinels:
  \`user_attention\` (park it and ask a person) or \`terminal\` (done).

## What work must have to enter

\`entryRules\` is an ordered list of what an item must have to enter the
pipeline. Rules are declared data: each but a \`module\` rule can only ask
about what EO already holds on the item. EO checks them when an item is
created on the pipeline, when a job is saved and each time it fires, and when
an item moves in from another pipeline, by hand or by a route. A refusal names
everything missing at once. A route that is refused leaves the item where it
is and asks a person.

- **\`kind\`** — \`field\` (with \`field\`, a spec field by name),
  \`description\`, \`workspace\`, \`module\`, or a kind a pack contributes,
  which \`registry_get\` lists.
- **\`module\`** — for a \`module\` rule, the id of an approved module whose
  manifest says \`entryCheck: true\`. EO runs it on the item as it would enter,
  and lets it in only when it answers \`pass\`; its \`refuse\` reason is shown.
  A crash, a timeout or a module that cannot run keeps the item out too. It runs
  only once every other rule is met, once per module, in the order listed.
  A job's save does not run it; each firing does.
- **\`timeoutMs\`** — how long a \`module\` rule's check may take: 30 seconds
  when left out, never more than ten minutes.
- **\`types\`** — the qualified item types it applies to, such as
  \`developer:story\`. Left out, it applies to every type. A \`field\` rule fails
  on an item whose type has no such field, so narrow it with \`types\`.
- **\`message\`** — your own words for it, shown instead of the generated ones.

A value is missing when it is null, absent, an empty or whitespace-only
string, or an empty array. \`0\` and \`false\` are present.

\`pipeline_get\` shows them. In \`pipeline_save\`, leaving \`entryRules\` out keeps
what the pipeline has and \`[]\` clears them. A rule naming a field or a type
this project does not have is refused, and so is a kind nothing contributes,
and a \`module\` rule whose module is missing, unapproved or no entry check.
Changing them files a new version, and an item already on the pipeline is not
checked again. They replace nothing a module step does after entry: a rule
stops work at the door, and a module step can still check anything once it is in.

## Then validate, then save

\`pipeline_validate\` takes the same graph and writes nothing. It reports
what would refuse to publish — an unreachable step, a duplicate result key,
a route to a step that does not exist. Run it, fix what it says, and only
then \`pipeline_save\`. A blocking problem is refused at save anyway; finding
out at validate is cheaper and says more.

## Nothing in it may only work on your machine

A pipeline is meant to be shared: exported to another installation,
imported from a pack, published by an organisation. So nothing you write
into one may hardcode a value that only holds where it was written. This
applies to **modules, module test cases, pipeline steps and agent
instructions alike** — not only to module code. A value that only holds
here passes every test on this machine and breaks silently on the next.

Never write in:

- **Absolute or home-directory paths** — \`/home/…\`, \`/Users/…\`,
  \`C:\\…\`, \`~/…\`.
- **User names, host names or local ports** — somebody's login, a
  machine's name, \`localhost:5173\`, \`127.0.0.1:8080\`.
- **One operating system's shell, commands or path separators** —
  \`bash -c\`, \`cmd /c\`, a binary only one system has, a path glued
  together with \`/\` or \`\\\` by hand rather than built with \`node:path\`.
- **Personal tooling** — a particular password manager, one person's
  signing setup, an alias from somebody's shell.

Anything that differs between installations — the repository, a branch,
a URL, how long to wait — goes in one of three places instead:

- **A step input with a sensible default**, which another installation
  overrides without touching code. A repository convention such as a
  default branch of \`main\` is fine written this way.
- **Read while the step runs**, from the checkout (\`ctx.cwd\`, git),
  from \`ctx.workspace\` (the base branch, the test command, the forge),
  from \`ctx.project\` (its item types and pipelines) or from the forge.
- **A declared environment variable or secret** — in a module, named in
  \`needs.env\`.

A module's test cases build every path they use from \`harness.cwd\`,
never from a path on this machine. Fake output a test case scripts is not
filesystem access, though: a path in a scripted \`stdout\` or \`stderr\` is
a realistic fixture, and it stays rather than being stripped out."#;

/// `UNBLOCK`, as `guides.ts` writes it (a template literal: `\`` and `\\` are escapes).
const UNBLOCK: &str = r#"# Why is nothing moving?

Work back along the chain. Each step tells you whether to stop or keep
going.

## 1. Is EO dispatching at all?

\`engine_status\`. If \`paused\` is true, nothing new starts however healthy
the board looks — \`engine_resume\` starts it again. The one exception is the
system agent, which carries on while paused, so its runs are no sign that
EO is not paused. \`activeRunCount\` says how many agents are working right
now.

## 2. Is somebody waiting on a person?

\`inbox_list\`. This is the fastest read there is. An agent that needed a
decision posts a comment, mentions the human, and **ends its run** — it does
not sit holding a subprocess. So a full inbox is not a queue of notices; it
is the reason the board is still.

\`everythingBlocked\` means every ticket that could be moving is waiting on
someone. That is worth saying out loud rather than inferring from a board
that merely looks quiet.

## 3. Answer it

\`comment_post\` with \`parentId\` set to the comment that asked. Filing the
answer under the question is what marks the mention addressed and lets the
parked run resume; a reply posted at the top of the thread reads fine to a
person and clears nothing.

Mention an agent by name to hand it work. Mention the human to ask
something. There is no other channel — no inbox to write to, no side
message.

## 4. EO's own messages

Beside the tickets' questions, \`inbox_list\` lists EO's messages to the
person — about no ticket, so nothing on a thread clears them. Each comes
with its id and the answers it offers. \`message_answer\` answers one for
the person with one of those answers, and \`message_dismiss\` closes one
unanswered; either is refused, with the reason, if the message is not
open or not the person's. The message records who handled it.

A usage-limit hold is one of these: when a backend's plan window is
full, work on it waits, and where EO cannot tell when the window
refreshes it waits until somebody says it is back. \`message_answer\`
with Carry on now on that message lifts the hold on the next dispatch,
exactly as the person's press in the Inbox does. Dismissing it does not
lift the hold: where EO knows when the window resets, the hold still
lifts then; where it does not, the work waits until EO is next started.

## 5. If a specific ticket is stuck

\`ticket_get\` on it, and read in this order:

- **a run is in progress** — nothing is wrong; it is being worked on, and
  move or delete will refuse until it ends or you pass \`cancelActiveRun\`.
- **its last run was cancelled** — somebody stopped it, and EO does not
  offer that step again by itself; the thread says so where it happened.
  Mention the agent whose step it is, move the ticket, or \`ticket_hold\`
  then \`ticket_resume\` to have it picked up again.
- **held** — someone parked it by hand. \`ticket_resume\` unparks it, and it
  stays on the step it was already on.
- **waits for** — an open dependency. It will not dispatch until those
  reach a terminal step. Chase those tickets, not this one.
- **the last run failed** — read the transcript with \`run_events\`, from
  \`fromSeq: 0\`, following \`nextSeq\` until it comes back null."#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_format_as_js() {
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        assert_eq!(to_precision(0.123_456, 3), "0.123");
        assert_eq!(to_precision(123_456.0, 3), "1.23e+5");
        assert_eq!(to_precision(0.0, 3), "0.00");
        assert_eq!(locale_number(1234.5), "1,234.5");
        assert_eq!(locale_number(1_000_000.0), "1,000,000");
        assert_eq!(locale_number(0.0005), "0.001");
        assert_eq!(locale_number(999.9996), "1,000");
    }

    #[test]
    fn stamps_are_utc_to_the_second() {
        assert_eq!(stamp(&Js::owned(json!(0))), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(&Js::owned(json!("x"))), "unknown");
        assert_eq!(stamp(&Js::owned(json!(null))), "unknown");
    }

    #[test]
    fn legacy_shape_renames_keys_only() {
        let out =
            to_legacy_shape(json!({ "items": [{ "itemId": "a", "title": "item" }] })).unwrap();
        assert_eq!(
            out,
            json!({ "tickets": [{ "ticketId": "a", "title": "item" }] })
        );
    }

    #[test]
    fn split_arguments_reports_issues_by_path() {
        let out = split_arguments(
            json!({ "limit": 1001, "offset": -1, "id": "x" }),
            json!(["fields", "where", "sort", "limit", "offset"]),
        )
        .unwrap();
        assert_eq!(
            out["issues"],
            json!([
                "limit: limit is at most 1,000; page with offset for more.",
                "offset: offset cannot be negative."
            ])
        );
        let out = split_arguments(
            json!({ "sort": { "path": "a" }, "id": "x" }),
            json!(["sort"]),
        )
        .unwrap();
        assert_eq!(
            out["narrowing"],
            json!({ "sort": { "path": "a", "direction": "asc" } })
        );
        assert_eq!(out["rest"], json!({ "id": "x" }));
    }

    #[test]
    fn matches_each_operator() {
        let row = json!({ "title": "The Rate", "n": 3, "tags": ["a", "b"] });
        let holds = |c: Value| matches(row.clone(), c).unwrap();
        assert_eq!(
            holds(json!({ "path": "title", "op": "contains", "value": "rate" })),
            json!(true)
        );
        assert_eq!(
            holds(json!({ "path": "n", "op": "gt", "value": 2 })),
            json!(true)
        );
        assert_eq!(
            holds(json!({ "path": "tags", "op": "contains", "value": "b" })),
            json!(true)
        );
        assert_eq!(
            holds(json!({ "path": "missing", "op": "exists", "value": false })),
            json!(true)
        );
        assert_eq!(
            holds(json!({ "path": "n", "op": "like" })),
            undefined_value()
        );
    }

    #[test]
    fn narrowing_pages_and_counts() {
        let data = json!({ "tickets": [{ "key": "A" }, { "key": "B" }, { "key": "C" }] });
        let out = narrow_answer(
            data,
            Some("items".into()),
            json!({ "limit": 2, "fields": ["tickets.key"] }),
        )
        .unwrap();
        assert_eq!(
            out["data"],
            json!({ "tickets": [{ "key": "A" }, { "key": "B" }], "total": 3, "returned": 2, "nextOffset": 2 })
        );
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .starts_with("3 tickets matched; 2 returned; the next page starts at offset 2.")
        );
    }

    #[test]
    fn void_channels_and_unknown_ones() {
        assert!(is_void_channel(json!("agents:list")).unwrap());
        assert!(!is_void_channel(json!("items:list")).unwrap());
        assert!(is_void_channel(json!("nope")).is_err());
    }

    #[test]
    fn guides_unescape_their_template_literals() {
        let guide = guide_named("eo_orient".into()).unwrap().unwrap();
        assert!(guide["body"].as_str().unwrap().contains("`projectId`"));
        assert!(guide_named("nope".into()).unwrap().is_none());
    }

    #[test]
    fn renders_say_when_there_is_nothing() {
        assert_eq!(
            render_projects(json!({ "projects": [] })).unwrap(),
            "No projects yet. EO needs one before there is any work to look at."
        );
        assert!(render_projects(json!(null)).is_err());
        assert_eq!(
            render_job_saved("updated".into(), json!({ "job": null })).unwrap(),
            "Nothing was updated."
        );
    }

    #[test]
    fn registry_reads_a_set_of_pack_actions() {
        let out = render_registry(json!({ "roles": [], "builtins": [], "actionSettings": [{ "role": "r", "action": "assist", "learningReview": false }] })).unwrap();
        assert!(out.contains("- r / assist: learning review off"));
    }
}
