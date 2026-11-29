//! The Rust port of `packages/core/src/registry/core.ts`: the functions the core ships itself
//! (EO-459), and how `wait_until` reads the moment it waits for.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). `zoneOffsetMs` reads
//! its zone through `Intl.DateTimeFormat("en-US", { timeZone, ... })`, so this port answers as
//! V8 and ICU do, the way `rust/desktop-schedule-rs` answers for EO's other time-zone code
//! (its zone resolution is copied from there): the names ICU accepts, the offsets of the IANA
//! release ICU bundles (2026e, through the same pinned `jiff-tzdb`), and ICU's proleptic
//! Gregorian calendar, which writes a year before 1 AD as its era year. `Date.UTC` is V8's,
//! two-digit years included.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, number_value};
use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};
use serde_json::{Map, Value, json};

const WAIT_UNTIL_ACTION: &str = "wait_until";
const WAIT_UNTIL_REACHED_RESULT: &str = "reached";
const WAIT_UNTIL_AT_INPUT: &str = "at";
const WAIT_UNTIL_FIELD_INPUT: &str = "field";
// recorded-literal: the constant FAILED_RESULT from @eo/core
const FAILED_RESULT: &str = "failed";
const CORE_BUILTIN_ACTIONS: [&str; 1] = [WAIT_UNTIL_ACTION];

/// A result holding a `Map`, as a `{"$map": [..]}` marker (as `rust/desktop-schedule-rs`
/// returns its `Set`s). The generated binary wire has no way to return a `Map`, so this refuses
/// to serialize into a `serde_json::Value`, which is what the wire does: the JS bindings then
/// run the call through the JSON bridge, which revives the marker.
#[derive(Debug, Default, PartialEq)]
pub struct WithMaps(pub Value);

impl serde::Serialize for WithMaps {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if std::any::type_name::<S::Ok>() == std::any::type_name::<Value>() {
            return Err(serde::ser::Error::custom(
                "TypeError: the port returned a Map, which only the JSON bridge carries",
            ));
        }
        self.0.serialize(s)
    }
}

/// Port of `coreBuiltins` (`packages/core/src/registry/core.ts:83`).
pub fn core_builtins() -> Result<WithMaps, String> {
    let entry = json!({
        "label": "Wait until a date and time",
        "results": [WAIT_UNTIL_REACHED_RESULT, FAILED_RESULT],
        "inputs": {
            WAIT_UNTIL_AT_INPUT: {
                "type": "string",
                "description": format!("The moment to wait for: a date and time with a time zone, such as \"2026-11-01T09:00+01:00\" or \"2026-11-01T09:00[Europe/Paris]\". Set this or \"{WAIT_UNTIL_FIELD_INPUT}\", not both."),
            },
            WAIT_UNTIL_FIELD_INPUT: {
                "type": "string",
                "description": format!("The name of a field on the item that holds the moment instead, in the same form. Set this or \"{WAIT_UNTIL_AT_INPUT}\", not both."),
            },
        },
        "sideEffects": false,
        "watch": true,
    });
    let entries: Vec<Value> = CORE_BUILTIN_ACTIONS
        .iter()
        .map(|a| json!([a, entry]))
        .collect();
    Ok(WithMaps(json!({ "$map": entries })))
}

/// Port of `isCoreBuiltin` (`packages/core/src/registry/core.ts:88`).
pub fn is_core_builtin(action: Option<String>) -> Result<bool, String> {
    Ok(action.is_some_and(|a| CORE_BUILTIN_ACTIONS.contains(&a.as_str())))
}

// ── Zones, as ICU reads them (from `rust/desktop-schedule-rs`) ──

/// ICU's legacy IDs that the IANA table no longer (or never did) carry, and the zone each is.
const ICU_LINKS: &[(&str, &str)] = &[
    ("ACT", "Australia/Darwin"),
    ("AET", "Australia/Sydney"),
    ("AGT", "America/Buenos_Aires"),
    ("ART", "Africa/Cairo"),
    ("AST", "America/Anchorage"),
    ("BET", "America/Sao_Paulo"),
    ("BST", "Asia/Dhaka"),
    ("CAT", "Africa/Maputo"),
    ("CNT", "America/St_Johns"),
    ("CST", "America/Chicago"),
    ("CTT", "Asia/Shanghai"),
    ("EAT", "Africa/Nairobi"),
    ("ECT", "Europe/Paris"),
    ("IET", "America/Indianapolis"),
    ("IST", "Asia/Calcutta"),
    ("JST", "Asia/Tokyo"),
    ("MIT", "Pacific/Apia"),
    ("NET", "Asia/Yerevan"),
    ("NST", "Pacific/Auckland"),
    ("PLT", "Asia/Karachi"),
    ("PNT", "America/Phoenix"),
    ("PRT", "America/Puerto_Rico"),
    ("PST", "America/Los_Angeles"),
    ("SST", "Pacific/Guadalcanal"),
    ("VST", "Asia/Saigon"),
    ("Canada/East-Saskatchewan", "America/Regina"),
    ("US/Pacific-New", "America/Los_Angeles"),
];

/// ICU's `SystemV/` zones: a fixed standard offset, and for the `..DT` ones the old US rule
/// from 1902 on, but for 1974 and 1975, when daylight time ran through the winter.
const SYSTEM_V: &[&str] = &[
    "AST4", "AST4ADT", "CST6", "CST6CDT", "EST5", "EST5EDT", "HST10", "MST7", "MST7MDT", "PST8",
    "PST8PDT", "YST9", "YST9YDT",
];
const SYSTEM_V_RULES_FROM: i64 = -2_145_916_800_000;
const SYSTEM_V_WINTERS: (i64, i64) = (126_230_400_000, 189_302_400_000);
const SYSTEM_V_WINTER_DAYLIGHT: [(i64, i64); 2] = [
    (126_669_600_000, 154_486_800_000),
    (162_352_800_000, 183_517_200_000),
];
const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_400_YEARS: i64 = 146_097 * MS_PER_DAY;

struct Zone {
    tz: TimeZone,
    system_v_standard: Option<i64>,
}

/// `±HH`, `±HHMM` or `±HH:MM`, the offset time zones V8 accepts.
fn offset_zone(name: &str) -> Option<i64> {
    let (sign, rest) = match name.chars().next()? {
        '+' => (1, &name[1..]),
        '-' => (-1, &name[1..]),
        '\u{2212}' => (-1, &name['\u{2212}'.len_utf8()..]),
        _ => return None,
    };
    let digits: String = match rest.as_bytes() {
        [_, _] | [_, _, _, _] => rest.into(),
        [a, b, b':', c, d] => [*a, *b, *c, *d].iter().map(|&x| char::from(x)).collect(),
        _ => return None,
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits
        .get(2..)
        .filter(|m| !m.is_empty())
        .map_or(Some(0), |m| m.parse().ok())?;
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes) * 60_000)
}

/// What `new Intl.DateTimeFormat("en-US", { timeZone })` accepts, and the zone it formats in.
fn resolve_zone(name: &str) -> Option<Zone> {
    let plain = |tz| Zone {
        tz,
        system_v_standard: None,
    };
    if let Some(ms) = offset_zone(name) {
        let seconds = i32::try_from(ms / 1000).ok()?;
        return Some(plain(TimeZone::fixed(Offset::from_seconds(seconds).ok()?)));
    }
    if let Some((_, target)) = ICU_LINKS
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(name))
    {
        return jiff::tz::db().get(target).ok().map(plain);
    }
    let system_v = name
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("SystemV/"))
        .and_then(|_| {
            SYSTEM_V
                .iter()
                .find(|id| id.eq_ignore_ascii_case(&name[8..]))
        });
    if let Some(id) = system_v {
        let has_dst = id.ends_with("DT");
        let rule = if has_dst {
            format!("{id},M4.5.0,M10.5.0")
        } else {
            (*id).to_owned()
        };
        let tz = TimeZone::posix(&rule).ok()?;
        let standard = tz.to_offset(Timestamp::UNIX_EPOCH);
        return Some(Zone {
            tz,
            system_v_standard: has_dst.then_some(i64::from(standard.seconds()) * 1000),
        });
    }
    if name.eq_ignore_ascii_case("Factory") || name.eq_ignore_ascii_case("Etc/Unknown") {
        return None;
    }
    jiff::tz::db().get(name).ok().map(plain)
}

/// The zone's offset at a UTC millisecond, in ms. Beyond the years the table spans, the
/// earliest offset holds before and the final rule (which repeats every 400 years) after.
fn offset_ms(zone: &Zone, ms: i64) -> i64 {
    if let Some(standard) = zone.system_v_standard {
        let local = ms + standard;
        if local < SYSTEM_V_RULES_FROM {
            return standard;
        }
        if (SYSTEM_V_WINTERS.0..SYSTEM_V_WINTERS.1).contains(&local) {
            let daylight = SYSTEM_V_WINTER_DAYLIGHT
                .iter()
                .any(|(from, to)| (*from..*to).contains(&local));
            return standard + if daylight { 3_600_000 } else { 0 };
        }
    }
    let (min, max) = (
        Timestamp::MIN.as_millisecond(),
        Timestamp::MAX.as_millisecond(),
    );
    let mut at = ms;
    if at > max {
        at -= ((at - max) / MS_PER_400_YEARS + 1) * MS_PER_400_YEARS;
    }
    Timestamp::from_millisecond(at.max(min))
        .map_or(0, |ts| i64::from(zone.tz.to_offset(ts).seconds()) * 1000)
}

/// The proleptic Gregorian date of a day number since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// V8's `Date.UTC(year, month, day, hours, minutes, seconds, ms)` over whole numbers, with
/// `TimeClip`: `None` for NaN.
fn date_utc(year: i64, month: i64, day: i64, h: i64, m: i64, s: i64, ms: i64) -> Option<i64> {
    let year = if (0..=99).contains(&year) {
        1900 + year
    } else {
        year
    };
    let (y, m0) = (year + month.div_euclid(12), month.rem_euclid(12));
    let days_to = |y: i64| {
        365 * (y + 399_999) + (y + 399_999) / 4 - (y + 399_999) / 100 + (y + 399_999) / 400
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let before =
        [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][usize::try_from(m0).ok()?];
    let days = days_to(y) - days_to(1970) + before + i64::from(leap && m0 >= 2) + day - 1;
    let time = days * MS_PER_DAY + h * 3_600_000 + m * 60_000 + s * 1000 + ms;
    (time.abs() <= 8_640_000_000_000_000).then_some(time)
}

/// `zoneOffsetMs`: the milliseconds a zone is ahead of UTC at `utc`, as the original reads
/// them back from `formatToParts` and `Date.UTC`, or `None` for a zone ICU does not know.
fn zone_offset_ms(utc: i64, zone: &str) -> Option<i64> {
    let zone = resolve_zone(zone)?;
    let local = utc + offset_ms(&zone, utc);
    let (year, month, day) = civil_from_days(local.div_euclid(MS_PER_DAY));
    // ICU writes a year before 1 AD as its era year (1 BC is 1).
    let year = if year < 1 { 1 - year } else { year };
    let in_day = local.rem_euclid(MS_PER_DAY) / 1000;
    let wall = date_utc(
        year,
        month - 1,
        day,
        in_day / 3600,
        in_day / 60 % 60,
        in_day % 60,
        0,
    )?;
    Some(wall - utc.div_euclid(1000) * 1000)
}

// ── Reading a moment ────────────────────────────────────────────

/// Up to `max` leading ASCII digits (at least `min`), and the rest.
fn digits(text: &str, min: usize, max: usize) -> Option<(&str, &str)> {
    let n = text
        .bytes()
        .take(max)
        .take_while(u8::is_ascii_digit)
        .count();
    (n >= min).then(|| text.split_at(n))
}

/// The groups of `DATE_TIME`: year, month, day, hour, minute, second, fraction, zone.
fn date_time(text: &str) -> Option<([i64; 7], &str)> {
    let number = |d: &str| d.parse::<i64>().ok();
    let (year, rest) = digits(text, 4, 4)?;
    let (month, rest) = digits(rest.strip_prefix('-')?, 2, 2)?;
    let (day, rest) = digits(rest.strip_prefix('-')?, 2, 2)?;
    let rest = rest.strip_prefix(['T', ' '])?;
    let (hour, rest) = digits(rest, 2, 2)?;
    let (minute, mut rest) = digits(rest.strip_prefix(':')?, 2, 2)?;
    let (mut second, mut fraction) = (0, 0);
    if let Some((s, after)) = rest.strip_prefix(':').and_then(|r| digits(r, 2, 2)) {
        second = number(s)?;
        rest = after;
        if let Some((f, after)) = rest.strip_prefix('.').and_then(|r| digits(r, 1, 3)) {
            fraction = number(&format!("{f:0<3}"))?;
            rest = after.trim_start_matches(|c: char| c.is_ascii_digit());
        }
    }
    let zone = rest.trim_start_matches(is_js_whitespace);
    // `(.*)$`: a line terminator cannot be in it.
    if zone.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let parts = [
        number(year)?,
        number(month)? - 1,
        number(day)?,
        number(hour)?,
        number(minute)?,
        second,
        fraction,
    ];
    Some((parts, zone))
}

/// `OFFSET`: `Some(None)` for `Z`, `Some(Some((sign, hours, minutes)))` for an offset.
fn offset(zone: &str) -> Option<Option<(i64, i64, i64)>> {
    if zone == "Z" || zone == "z" {
        return Some(None);
    }
    let sign = match zone.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, rest) = digits(&zone[1..], 2, 2)?;
    let (minutes, rest) = digits(rest.strip_prefix(':').unwrap_or(rest), 2, 2)?;
    rest.is_empty()
        .then(|| Some((sign, hours.parse().ok()?, minutes.parse().ok()?)))?
        .map(Some)
}

/// `ZONE_NAME`: `[name]`, or a bare name.
fn zone_name(zone: &str) -> Option<&str> {
    if let Some(inner) = zone.strip_prefix('[').and_then(|z| z.strip_suffix(']')) {
        return (!inner.is_empty() && !inner.contains(']')).then_some(inner);
    }
    let mut chars = zone.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    (first_ok && chars.all(|c| c.is_ascii_alphanumeric() || "_+-/".contains(c))).then_some(zone)
}

fn parse_zoned(text: &str) -> Option<i64> {
    let ([year, month, day, hour, minute, second, fraction], zone) =
        date_time(text.trim_matches(is_js_whitespace))?;
    let wall = date_utc(year, month, day, hour, minute, second, fraction)?;
    let (check_year, check_month, check_day) = civil_from_days(wall.div_euclid(MS_PER_DAY));
    if check_year != year || check_month - 1 != month || check_day != day {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    if let Some(offset) = offset(zone) {
        let Some((sign, hours, minutes)) = offset else {
            return Some(wall);
        };
        if hours > 23 || minutes > 59 {
            return None;
        }
        return Some(wall - sign * (hours * 60 + minutes) * 60_000);
    }

    let name = zone_name(zone)?;
    // The wall time read in that zone. Asked twice, because the offset at the guess can
    // differ from the offset at the answer when a clock change falls between them.
    let first = zone_offset_ms(wall, name)?;
    let settled = zone_offset_ms(wall - first, name).unwrap_or(first);
    let instant = wall - settled;
    // And read back: a wall time inside the hour a clock skips forward is no moment at all.
    let read_back = zone_offset_ms(instant, name)?;
    (instant + read_back == wall).then_some(instant)
}

/// Port of `parseZonedDateTime` (`packages/core/src/registry/core.ts:155`).
#[expect(
    clippy::cast_precision_loss,
    reason = "a clipped time value is below 2^53"
)]
pub fn parse_zoned_date_time(text: String) -> Result<Value, String> {
    Ok(parse_zoned(&text).map_or(Value::Null, |ms| number_value(ms as f64)))
}

/// `JSON.stringify(value)`, for the values a step input or a spec field holds; `None` where it
/// writes nothing.
fn stringify(value: &Js<'_>, out: &mut String) -> Result<bool, String> {
    if let Some(o) = value
        .json()
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1)
    {
        match o.iter().next() {
            Some((tag, _)) if tag == "$map" || tag == "$set" => out.push_str("{}"),
            Some((tag, Value::String(d))) if tag == "$date" && d == "Invalid" => {
                out.push_str("null")
            }
            Some((tag, Value::String(d))) if tag == "$date" => {
                write_string(&d.encode_utf16().collect::<Vec<_>>(), out)
            }
            Some((tag, _)) if tag == "$bigint" => {
                return Err("TypeError: Do not know how to serialize a BigInt".into());
            }
            _ => return stringify_plain(value, out),
        }
        return Ok(true);
    }
    stringify_plain(value, out)
}

fn stringify_plain(value: &Js<'_>, out: &mut String) -> Result<bool, String> {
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
            let mut fields = Vec::new();
            for (k, inner) in o {
                let mut field = String::new();
                write_string(&k.encode_utf16().collect::<Vec<_>>(), &mut field);
                field.push(':');
                if stringify(&Js::of(inner), &mut field)? {
                    fields.push(field);
                }
            }
            out.push_str(&format!("{{{}}}", fields.join(",")));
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

/// `shown`: how a value reads back in a sentence, the text quoted, anything else as JSON.
fn shown(value: &Js<'_>) -> Result<String, String> {
    let mut out = String::new();
    Ok(if stringify(value, &mut out)? {
        out
    } else {
        value.to_js_string()
    })
}

const ZONED_EXAMPLE: &str = "a date and time with a time zone, such as \"2026-11-01T09:00+01:00\" or \"2026-11-01T09:00[Europe/Paris]\"";

/// The moment a string holds, `typeof value === "string" ? parseZonedDateTime(value) : null`.
fn moment_of(value: &Js<'_>) -> Option<i64> {
    value.as_string().and_then(|text| parse_zoned(&text))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a clipped time value is below 2^53"
)]
fn reached(at: i64, source: String) -> Value {
    json!({ "ok": true, "at": number_value(at as f64), "source": source })
}

/// `Object.hasOwn(spec, field) ? spec[field] : undefined`.
fn own(spec: &Js<'_>, field: &str) -> Result<Value, String> {
    let index = field
        .parse::<usize>()
        .ok()
        .filter(|i| i.to_string() == field);
    let found = match spec.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o)
            if o.len() == 1
                && (o.contains_key("$map")
                    || o.contains_key("$set")
                    || o.contains_key("$date")) =>
        {
            None
        }
        Kind::Object(o) => o.get(field).cloned(),
        Kind::Array(a) if field == "length" => Some(Value::from(a.len())),
        Kind::Array(a) => index.and_then(|i| a.get(i)).cloned(),
        Kind::String(u) if field == "length" => Some(Value::from(u.len())),
        Kind::String(u) => index.and_then(|i| u.get(i)).map(|unit| {
            String::from_utf16(&[*unit]).map_or_else(|_| json!({ "$utf16": [unit] }), Value::String)
        }),
        _ => None,
    };
    Ok(found.unwrap_or_else(eo_js::undefined_value))
}

/// Port of `waitUntilMoment` (`packages/core/src/registry/core.ts:211`).
pub fn wait_until_moment(inputs: Value, spec: Option<Value>) -> Result<Value, String> {
    let inputs = Js::of(&inputs);
    // A string's and an array's `at` is the method their prototype has.
    let method = matches!(inputs.kind(), Kind::String(_) | Kind::Array(_));
    let at = inputs.get(WAIT_UNTIL_AT_INPUT)?;
    let field = inputs.get(WAIT_UNTIL_FIELD_INPUT)?;
    let has_at = method || (!at.is_undefined() && !at.is_str(""));
    let has_field = !field.is_undefined() && !field.is_str("");
    let (a, f) = (WAIT_UNTIL_AT_INPUT, WAIT_UNTIL_FIELD_INPUT);
    let refuse = |reason: String| json!({ "ok": false, "reason": reason });

    if has_at && has_field {
        return Ok(refuse(format!(
            "This step sets both the \"{a}\" and the \"{f}\" inputs, so it cannot tell which moment to wait for. Set one of them."
        )));
    }
    if !has_at && !has_field {
        return Ok(refuse(format!(
            "This step has nothing to wait for: set its \"{a}\" input to {ZONED_EXAMPLE}, or its \"{f}\" input to the name of a field that holds one."
        )));
    }

    if method {
        let shown = "function at() { [native code] }";
        return Ok(refuse(format!(
            "The \"{a}\" input is {shown}, which is not {ZONED_EXAMPLE}."
        )));
    }
    if has_at {
        return Ok(match moment_of(&at) {
            None => refuse(format!(
                "The \"{a}\" input is {}, which is not {ZONED_EXAMPLE}.",
                shown(&at)?
            )),
            Some(moment) => reached(moment, format!("the \"{a}\" input")),
        });
    }

    let Some(name) = field.as_string() else {
        return Ok(refuse(format!(
            "The \"{f}\" input is {}, which is not the name of a field.",
            shown(&field)?
        )));
    };
    let spec = spec.unwrap_or(Value::Null);
    let spec = Js::of(&spec);
    let value = if spec.is_null() {
        eo_js::undefined_value()
    } else {
        own(&spec, &name)?
    };
    let value = Js::of(&value);
    let missing = |reason: String| {
        let mut out = Map::new();
        out.insert("ok".into(), Value::Bool(false));
        out.insert("field".into(), Value::String(name.clone()));
        out.insert("reason".into(), Value::String(reason));
        Value::Object(out)
    };
    if value.is_nullish() || value.is_str("") {
        return Ok(missing(format!(
            "The \"{name}\" field is not set on this item, so there is no date to wait for."
        )));
    }
    Ok(match moment_of(&value) {
        None => missing(format!(
            "The \"{name}\" field holds {}, which is not {ZONED_EXAMPLE}.",
            shown(&value)?
        )),
        Some(moment) => reached(moment, format!("the \"{name}\" field")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<f64> {
        parse_zoned_date_time(text.into())
            .ok()
            .and_then(|v| v.as_f64())
    }

    #[test]
    fn reads_offsets_and_named_zones() {
        assert_eq!(parse("2026-11-01T09:00Z"), Some(1_793_523_600_000.0));
        assert_eq!(
            parse("2026-11-01T09:00:30+01:00"),
            Some(1_793_520_030_000.0)
        );
        assert_eq!(parse("2026-11-01 09:00-0530"), Some(1_793_543_400_000.0));
        assert_eq!(parse("2026-11-01T09:00:00.25Z"), Some(1_793_523_600_250.0));
        assert_eq!(
            parse("2026-11-01T09:00[Europe/Paris]"),
            Some(1_793_520_000_000.0)
        );
        assert_eq!(
            parse("2026-11-01T09:00 America/New_York"),
            Some(1_793_541_600_000.0)
        );
        assert_eq!(parse("2026-03-08T02:30[America/New_York]"), None);
        assert_eq!(
            parse("2026-03-08T01:30[America/New_York]"),
            Some(1_772_951_400_000.0)
        );
        assert_eq!(parse("1970-01-01T00:00\n Z"), Some(0.0));
        assert_eq!(parse("1970-01-01T00:00 Z\n"), Some(0.0));
        assert_eq!(parse("1970-01-01T00:00 [UTC\n]"), None);
    }

    #[test]
    fn refuses_what_is_out_of_range_or_zoneless() {
        for text in [
            "2026-11-01T09:00",
            "2026-11-01",
            "2026-11-01T09:00[Mars/Olympus]",
            "2026-02-30T09:00Z",
            "2026-11-01T25:00Z",
            "0050-01-01T00:00Z",
            "2026-11-01T09:00+24:00",
            "",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn reads_the_moment_from_an_input_or_a_field() {
        let at = json!({ "ok": true, "at": 1_793_520_000_000_i64, "source": "the \"at\" input" });
        assert_eq!(
            wait_until_moment(json!({ "at": "2026-11-01T09:00+01:00" }), None),
            Ok(at)
        );
        let due = wait_until_moment(
            json!({ "field": "due" }),
            Some(json!({ "due": "2026-11-01T09:00[Europe/Paris]" })),
        );
        assert_eq!(
            due.map(|d| d["source"].clone()),
            Ok(json!("the \"due\" field"))
        );
        let number = wait_until_moment(json!({ "field": "due" }), Some(json!({ "due": 17 })));
        assert_eq!(
            number.map(|d| d["reason"].clone()),
            Ok(json!(format!(
                "The \"due\" field holds 17, which is not {ZONED_EXAMPLE}."
            )))
        );
        let set = wait_until_moment(json!({ "at": { "$set": [1] } }), None);
        assert_eq!(
            set.map(|d| d["reason"].clone()),
            Ok(json!(format!(
                "The \"at\" input is {{}}, which is not {ZONED_EXAMPLE}."
            )))
        );
        assert!(
            wait_until_moment(
                json!({ "field": "due" }),
                Some(json!({ "$undefined": true }))
            )
            .is_err()
        );
        assert!(wait_until_moment(Value::Null, None).is_err());
        let missing = wait_until_moment(
            json!({ "field": "due" }),
            Some(json!({ "$map": [["due", "x"]] })),
        );
        assert_eq!(missing.map(|d| d["field"].clone()), Ok(json!("due")));
        assert_eq!(is_core_builtin(Some("wait_until".into())), Ok(true));
        assert_eq!(is_core_builtin(None), Ok(false));
    }
}
