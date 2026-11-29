//! The Rust port of `apps/desktop/src/main/schedule/`: the cron matcher (`cron.ts`) and
//! wall-clock time in a named zone (`timeZone.ts`).
//!
//! A faithful translation. `timeZone.ts` reads its zone table through
//! `Intl.DateTimeFormat("en-US", { timeZone, hourCycle: "h23", ... })`, so this port answers
//! as V8 and ICU answer: the zone names ICU accepts (ASCII case-insensitive, its legacy
//! three-letter and `SystemV/` IDs, `±HH:MM` offsets), the offsets of the IANA database
//! release ICU bundles (2026e, through `jiff-tzdb`), and ICU's proleptic Gregorian calendar,
//! which writes a year before 1 AD as its era year. The calendar
//! arithmetic `cron.ts` borrows from `Date` is V8's `Date.UTC`, two-digit years included.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, number_value, string_to_number};
use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------------
// timeZone.ts
// ---------------------------------------------------------------------------------------------

/// A wall-clock minute. Numbers, as in JS: the calendar walk in `cron.ts` can make them NaN.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ZonedParts {
    year: f64,
    month: f64,
    day: f64,
    hour: f64,
    minute: f64,
}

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
/// (last Sunday of April to last Sunday of October, at 02:00) from 1902 on, but for 1974 and
/// 1975, when daylight time ran through the winter.
const SYSTEM_V: &[&str] = &[
    "AST4", "AST4ADT", "CST6", "CST6CDT", "EST5", "EST5EDT", "HST10", "MST7", "MST7MDT", "PST8",
    "PST8PDT", "YST9", "YST9YDT",
];
/// 1902-01-01T00:00 local standard time: before it a `SystemV/` zone keeps standard time.
const SYSTEM_V_RULES_FROM: i64 = -2_145_916_800_000;
/// 1974 and 1975 in local standard time, and their daylight time: 6 January to 24 November
/// 1974 and 23 February to 26 October 1975, from 02:00 standard to 02:00 daylight.
const SYSTEM_V_WINTERS: (i64, i64) = (126_230_400_000, 189_302_400_000);
const SYSTEM_V_WINTER_DAYLIGHT: [(i64, i64); 2] = [
    (126_669_600_000, 154_486_800_000),
    (162_352_800_000, 183_517_200_000),
];

const MS_PER_MINUTE: i64 = 60_000;
const MS_PER_DAY: i64 = 86_400_000;
/// The Gregorian calendar repeats every 400 years, and so does every zone's final rule.
const MS_PER_400_YEARS: i64 = 146_097 * MS_PER_DAY;

#[derive(Clone)]
struct Zone {
    tz: TimeZone,
    /// For a `SystemV/` rule zone: its standard offset in ms, for the years its rule skips.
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
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes) * MS_PER_MINUTE)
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
        // 1 January is standard time under every rule here.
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

thread_local! {
    /// One resolved zone per name, kept: `formatters` in the original.
    static FORMATTERS: RefCell<HashMap<String, Zone>> = RefCell::new(HashMap::new());
}

/// `formatterFor(timeZone)`: throws for a name the zone table does not know.
fn formatter_for(time_zone: &str) -> Result<Zone, String> {
    if let Some(zone) = FORMATTERS.with(|f| f.borrow().get(time_zone).cloned()) {
        return Ok(zone);
    }
    let made = resolve_zone(time_zone)
        .ok_or_else(|| format!("RangeError: Invalid time zone specified: {time_zone}"))?;
    FORMATTERS.with(|f| f.borrow_mut().insert(time_zone.to_owned(), made.clone()));
    Ok(made)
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
    // INFALLIBLE: `at` is clamped into the range `Timestamp` holds.
    Timestamp::from_millisecond(at.max(min))
        .map_or(0, |ts| i64::from(zone.tz.to_offset(ts).seconds()) * 1000)
}

/// ICU's calendar for a local day number, as V8 sets it up: proleptic Gregorian (no Julian
/// cutover), with a year before 1 AD written as its era year (1 BC is 1).
fn icu_date(days: i64) -> (i64, i64, i64) {
    let (year, month, day) = civil_from_days(days);
    (if year < 1 { 1 - year } else { year }, month, day)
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

#[expect(clippy::cast_precision_loss, reason = "every value is below 2^53")]
fn parts_from_ms(local: i64, calendar: fn(i64) -> (i64, i64, i64)) -> ZonedParts {
    let days = local.div_euclid(MS_PER_DAY);
    let in_day = local.rem_euclid(MS_PER_DAY);
    let (year, month, day) = calendar(days);
    ZonedParts {
        year: year as f64,
        month: month as f64,
        day: day as f64,
        hour: (in_day / 3_600_000) as f64,
        minute: (in_day / MS_PER_MINUTE % 60) as f64,
    }
}

/// `new Date(x)`'s time value: `TimeClip`.
fn time_clip(time: f64) -> f64 {
    if time.abs() <= 8.64e15 {
        time.trunc() + 0.0
    } else {
        f64::NAN
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a clipped time value is an integer below 2^53"
)]
fn clipped_ms(time: f64) -> Option<i64> {
    let t = time_clip(time);
    (!t.is_nan()).then_some(t as i64)
}

fn zoned_parts(instant: f64, time_zone: &str) -> Result<ZonedParts, String> {
    let zone = formatter_for(time_zone)?;
    let ms = clipped_ms(instant).ok_or("RangeError: Invalid time value")?;
    Ok(parts_from_ms(ms + offset_ms(&zone, ms), icu_date))
}

fn parts_value(parts: ZonedParts) -> Value {
    json!({
        "year": number_value(parts.year),
        "month": number_value(parts.month),
        "day": number_value(parts.day),
        "hour": number_value(parts.hour),
        "minute": number_value(parts.minute),
    })
}

/// V8's `Date.UTC(year, month, day, hours, minutes)`.
fn date_utc(year: f64, month: f64, day: f64, hours: f64, minutes: f64) -> f64 {
    let to_integer = |x: f64| if x.is_nan() { 0.0 } else { x.trunc() };
    let mut year = year;
    if !year.is_nan() {
        let y = to_integer(year);
        if (0.0..=99.0).contains(&y) {
            year = 1900.0 + y;
        }
    }
    let day = make_day(year, month, day);
    let time = if [hours, minutes].iter().all(|x| x.is_finite()) {
        to_integer(hours) * 3_600_000.0 + to_integer(minutes) * 60_000.0
    } else {
        f64::NAN
    };
    if day.is_finite() && time.is_finite() {
        time_clip(time + day * 86_400_000.0)
    } else {
        f64::NAN
    }
}

/// V8's `MakeDay`, its integer arithmetic included.
#[expect(
    clippy::cast_possible_truncation,
    reason = "V8's FastD2I, within the range checked"
)]
fn make_day(year: f64, month: f64, date: f64) -> f64 {
    const LIMIT_YEAR: f64 = 1_000_000.0;
    const LIMIT_MONTH: f64 = 10_000_000.0;
    if !((-LIMIT_YEAR..=LIMIT_YEAR).contains(&year)
        && (-LIMIT_MONTH..=LIMIT_MONTH).contains(&month)
        && date.is_finite())
    {
        return f64::NAN;
    }
    let (mut y, mut m) = (year as i64, month as i64);
    y += m / 12;
    m %= 12;
    if m < 0 {
        m += 12;
        y -= 1;
    }
    let days_to = |y: i64| {
        365 * (y + 399_999) + (y + 399_999) / 4 - (y + 399_999) / 100 + (y + 399_999) / 400
    };
    let leap = !((y % 4 != 0) || (y % 100 == 0 && y % 400 != 0));
    let before =
        [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][usize::try_from(m).unwrap_or(0)];
    let day_from_year = days_to(y) - days_to(1970) + before + i64::from(leap && m >= 2);
    #[expect(clippy::cast_precision_loss, reason = "a day count below 2^53")]
    let whole = (day_from_year - 1) as f64;
    whole + date.trunc()
}

fn utc_of(parts: &ZonedParts) -> f64 {
    date_utc(
        parts.year,
        parts.month - 1.0,
        parts.day,
        parts.hour,
        parts.minute,
    )
}

fn offset_of(instant: f64, time_zone: &str) -> Result<f64, String> {
    let parts = zoned_parts(instant, time_zone)?;
    // Truncated to the minute on both sides: the formatter has no seconds,
    // so the seconds of `instant` would otherwise land in the offset.
    Ok(utc_of(&parts) - (instant / 60_000.0).floor() * 60_000.0)
}

fn instant_of(parts: &ZonedParts, time_zone: &str) -> Result<f64, String> {
    let as_if_utc = utc_of(parts);
    let first_guess = as_if_utc - offset_of(as_if_utc, time_zone)?;
    Ok(as_if_utc - offset_of(first_guess, time_zone)?)
}

/// Port of `isKnownTimeZone` (`apps/desktop/src/main/schedule/timeZone.ts:57`).
pub fn is_known_time_zone(time_zone: String) -> Result<bool, String> {
    Ok(resolve_zone(&time_zone).is_some())
}

/// Port of `zonedPartsOf` (`apps/desktop/src/main/schedule/timeZone.ts:67`).
pub fn zoned_parts_of(instant: f64, time_zone: String) -> Result<Value, String> {
    zoned_parts(instant, &time_zone).map(parts_value)
}

/// Port of `offsetAt` (`apps/desktop/src/main/schedule/timeZone.ts:77`).
pub fn offset_at(instant: f64, time_zone: String) -> Result<f64, String> {
    offset_of(instant, &time_zone)
}

/// Port of `instantOfZoned` (`apps/desktop/src/main/schedule/timeZone.ts:101`).
pub fn instant_of_zoned(parts: Value, time_zone: String) -> Result<f64, String> {
    let parts = Js::of(&parts);
    let read = |key| parts.get(key).map(|v| v.to_number());
    let parts = ZonedParts {
        year: read("year")?,
        month: read("month")?,
        day: read("day")?,
        hour: read("hour")?,
        minute: read("minute")?,
    };
    instant_of(&parts, &time_zone)
}

/// Port of `formatZonedClock` (`apps/desktop/src/main/schedule/timeZone.ts:108`).
pub fn format_zoned_clock(instant: f64, time_zone: String) -> Result<String, String> {
    let parts = zoned_parts(instant, &time_zone)?;
    let pad = |n: f64| format!("{:0>2}", number_to_string(n));
    Ok(format!("{}:{}", pad(parts.hour), pad(parts.minute)))
}

// ---------------------------------------------------------------------------------------------
// cron.ts
// ---------------------------------------------------------------------------------------------

struct FieldRange {
    name: &'static str,
    min: f64,
    max: f64,
    /// Sunday is both 0 and 7 in every cron there has ever been.
    fold7: bool,
}

const RANGES: [FieldRange; 5] = [
    FieldRange {
        name: "minute",
        min: 0.0,
        max: 59.0,
        fold7: false,
    },
    FieldRange {
        name: "hour",
        min: 0.0,
        max: 23.0,
        fold7: false,
    },
    FieldRange {
        name: "day of month",
        min: 1.0,
        max: 31.0,
        fold7: false,
    },
    FieldRange {
        name: "month",
        min: 1.0,
        max: 12.0,
        fold7: false,
    },
    FieldRange {
        name: "day of week",
        min: 0.0,
        max: 7.0,
        fold7: true,
    },
];

/// How far ahead a search will look before giving up: five years of days.
const HORIZON_DAYS: f64 = 366.0 * 5.0;

fn refusal(problem: String) -> Value {
    json!({ "ok": false, "problem": problem })
}

/// A `Set` as it crosses the bindings, in insertion order.
fn set_value(values: &[Value]) -> Value {
    json!({ "$set": values })
}

/// A result holding `Set`s, as `{"$set": [..]}` markers. The generated binary wire has no way
/// to return a `Set` (it would arrive as a plain object), so this refuses to serialize into a
/// `serde_json::Value`, which is what the wire does, with the wire's "returned another shape"
/// error: the JS bindings then run the call through the JSON bridge, which revives the markers.
#[derive(Debug, Default, PartialEq)]
pub struct WithSets(pub Value);

impl serde::Serialize for WithSets {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if std::any::type_name::<S::Ok>() == std::any::type_name::<Value>() {
            return Err(serde::ser::Error::custom(
                "TypeError: the port returned a Set, which only the JSON bridge carries",
            ));
        }
        self.0.serialize(s)
    }
}

/// Port of `parseCronExpression` (`apps/desktop/src/main/schedule/cron.ts:56`).
pub fn parse_cron_expression(expression: String) -> Result<WithSets, String> {
    parse_cron(&Js::owned(Value::String(expression))).map(WithSets)
}

/// `parseCronExpression(expression)`, for whatever value the caller passes as `expression`.
fn parse_cron(expression: &Js<'_>) -> Result<Value, String> {
    let expression = match expression.as_string() {
        Some(text) => text,
        None if expression.is_nullish() => return expression.get("trim").map(|_| Value::Null),
        None => return Err("TypeError: expression.trim is not a function".into()),
    };
    let trimmed = expression.trim_matches(is_js_whitespace);
    // `split(/\s+/)` of a trimmed string: "" stays one empty field.
    let fields: Vec<&str> = if trimmed.is_empty() {
        vec![""]
    } else {
        trimmed
            .split(is_js_whitespace)
            .filter(|f| !f.is_empty())
            .collect()
    };
    if fields.len() != 5 {
        return Ok(refusal(format!(
            "A schedule expression has five fields — minute, hour, day of month, month, day of week — and \"{trimmed}\" has {}.",
            fields.len()
        )));
    }

    let parsed: Vec<Result<Vec<f64>, String>> = RANGES
        .iter()
        .zip(&fields)
        .map(|(range, text)| parse_field(text, range))
        .collect();
    if let Some(Err(problem)) = parsed.iter().find(|result| result.is_err()) {
        return Ok(refusal(problem.clone()));
    }
    let values: Vec<Value> = parsed
        .into_iter()
        .map(|r| {
            set_value(
                &r.unwrap_or_default()
                    .into_iter()
                    .map(number_value)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    Ok(json!({
        "ok": true,
        "fields": {
            "minute": values[0],
            "hour": values[1],
            // A star is kept as `null` rather than "every number": cron ORs day-of-month
            // against day-of-week when both are restricted.
            "dayOfMonth": if fields[2] == "*" { Value::Null } else { values[2].clone() },
            "month": values[3],
            "dayOfWeek": if fields[4] == "*" { Value::Null } else { values[4].clone() },
        },
    }))
}

/// Digits and nothing else — no sign, no space, no decimal point (`/^\d+$/`).
fn whole_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// One field: a star, a range, a list member, a step. The values come back in `Set` order.
fn parse_field(text: &str, range: &FieldRange) -> Result<Vec<f64>, String> {
    let refuse = |detail: String| {
        Err(format!(
            "\"{text}\" is not a {} EO can read: {detail}",
            range.name
        ))
    };
    let mut values: Vec<f64> = Vec::new();
    if text.trim_matches(is_js_whitespace).is_empty() {
        return refuse("it is empty.".into());
    }

    for term in text.split(',') {
        let parts: Vec<&str> = term.split('/').collect();
        if parts.len() > 2 {
            return refuse(format!("\"{term}\" steps more than once."));
        }
        let (spec, step) = (parts[0], parts.get(1).copied());
        if spec.is_empty() {
            return refuse(format!("\"{term}\" has nothing before its \"/\"."));
        }
        if let Some(step) = step.filter(|s| !whole_number(s)) {
            return refuse(format!(
                "\"{term}\" steps by \"{step}\", which is not a whole number."
            ));
        }
        let every = step.map_or(1.0, string_to_number);
        if every < 1.0 {
            return refuse(format!(
                "\"{term}\" steps by {}, and a step is at least 1.",
                number_to_string(every)
            ));
        }

        let (from, to) = if spec == "*" {
            (range.min, range.max)
        } else {
            let bounds: Vec<&str> = spec.split('-').collect();
            if bounds.len() > 2 {
                return refuse(format!("\"{spec}\" is a range of a range."));
            }
            if !bounds.iter().all(|bound| whole_number(bound)) {
                return refuse(format!("\"{spec}\" is not a number or a range of them."));
            }
            let from = string_to_number(bounds[0]);
            // A bare number with a step means "from here on"; without one, only itself.
            let to = if bounds.len() == 2 {
                string_to_number(bounds[1])
            } else if step.is_none() {
                from
            } else {
                range.max
            };
            (from, to)
        };

        if from < range.min || to > range.max {
            return refuse(format!(
                "\"{term}\" is outside {}–{}.",
                number_to_string(range.min),
                number_to_string(range.max)
            ));
        }
        if from > to {
            return refuse(format!("\"{term}\" runs backwards."));
        }
        let mut value = from;
        while value <= to {
            let folded = if range.fold7 && value == 7.0 {
                0.0
            } else {
                value
            };
            if !values.contains(&folded) {
                values.push(folded);
            }
            value += every;
        }
    }
    Ok(values)
}

/// `new Set([value])`: a `Set` keeps `-0` as `+0`.
fn singleton_set(value: &Js<'_>) -> Value {
    match value.kind() {
        Kind::Number(n) => set_value(&[number_value(n + 0.0)]),
        _ => set_value(&[value.to_value()]),
    }
}

/// Port of `compileSchedule` (`apps/desktop/src/main/schedule/cron.ts:148`).
pub fn compile_schedule(schedule: Value) -> Result<WithSets, String> {
    let schedule = Js::of(&schedule);
    if schedule.get("kind")?.is_str("cron") {
        return parse_cron(&schedule.get("expression")?).map(WithSets);
    }
    let every_month: Vec<Value> = (1..=12).map(Value::from).collect();
    let minute = singleton_set(&schedule.get("minute")?);
    let hour = singleton_set(&schedule.get("hour")?);
    let day_of_week = if schedule.get("kind")?.is_str("weekly") {
        singleton_set(&schedule.get("weekday")?)
    } else {
        Value::Null
    };
    Ok(WithSets(json!({
        "ok": true,
        "fields": { "minute": minute, "hour": hour, "dayOfMonth": null, "month": set_value(&every_month), "dayOfWeek": day_of_week },
    })))
}

/// `set.has(n)` with `SameValueZero`, for a `Set` (or a `Map`'s keys) as it crosses the
/// bindings; anything else throws as calling `.has` on it would.
fn has(set: &Js<'_>, name: &str, n: f64) -> Result<bool, String> {
    let members: Vec<&Value> = match set.kind() {
        Kind::Undefined | Kind::Null => return set.get("has").map(|_| false),
        Kind::Object(o) if o.len() == 1 && o.get("$set").is_some_and(Value::is_array) => o["$set"]
            .as_array()
            .map(|a| a.iter().collect())
            .unwrap_or_default(),
        Kind::Object(o) if o.len() == 1 && o.get("$map").is_some_and(Value::is_array) => o["$map"]
            .as_array()
            .map(|a| a.iter().filter_map(|e| e.get(0)).collect())
            .unwrap_or_default(),
        _ => return Err(format!("TypeError: {name}.has is not a function")),
    };
    Ok(members.into_iter().any(|m| match Js::of(m).kind() {
        Kind::Number(x) => x == n || (x.is_nan() && n.is_nan()),
        _ => false,
    }))
}

/// Port of `nextOccurrenceAfter` (`apps/desktop/src/main/schedule/cron.ts:186`).
///
/// The result is a number or `null` as a `Value`: an `Option<f64>` reaches JS as `undefined`
/// on the JSON bridge, which a call with `Set`s in its `fields` takes.
pub fn next_occurrence_after(
    fields: Value,
    after: f64,
    time_zone: String,
) -> Result<Value, String> {
    next_occurrence(&Js::of(&fields), after, &time_zone)
        .map(|found| found.map_or(Value::Null, number_value))
}

fn next_occurrence(fields: &Js<'_>, after: f64, time_zone: &str) -> Result<Option<f64>, String> {
    let mut candidate = add_minutes(&zoned_parts(after, time_zone)?, 1.0);
    let limit = add_days(
        &ZonedParts {
            hour: 0.0,
            minute: 0.0,
            ..candidate
        },
        HORIZON_DAYS,
    );
    let beyond = |parts: &ZonedParts| compare(parts, &limit) > 0.0;

    while !beyond(&candidate) {
        if !has(&fields.get("month")?, "fields.month", candidate.month)? {
            candidate = start_of_next_month(&candidate);
            continue;
        }
        if !day_matches(fields, &candidate)? {
            candidate = add_days(&candidate, 1.0);
            continue;
        }
        if !has(&fields.get("hour")?, "fields.hour", candidate.hour)? {
            candidate = ZonedParts {
                hour: candidate.hour + 1.0,
                minute: 0.0,
                ..candidate
            };
            if candidate.hour > 23.0 {
                candidate = add_days(&candidate, 1.0);
            }
            continue;
        }
        if !has(&fields.get("minute")?, "fields.minute", candidate.minute)? {
            candidate = add_minutes(&candidate, 1.0);
            continue;
        }

        let instant = instant_of(&candidate, time_zone)?;
        // The wall time daylight saving skipped over is passed over.
        let reads_back = zoned_parts(instant, time_zone)?;
        if instant > after && compare(&reads_back, &candidate) == 0.0 {
            return Ok(Some(instant));
        }
        candidate = add_minutes(&candidate, 1.0);
    }
    Ok(None)
}

/// Cron's one genuinely strange rule: both restricted, day-of-month and day-of-week are ORed.
fn day_matches(fields: &Js<'_>, parts: &ZonedParts) -> Result<bool, String> {
    let day_of_month = fields.get("dayOfMonth")?;
    let day_of_week = fields.get("dayOfWeek")?;
    if day_of_month.is_null() && day_of_week.is_null() {
        return Ok(true);
    }
    if !day_of_month.is_null() && has(&day_of_month, "dayOfMonth", parts.day)? {
        return Ok(true);
    }
    Ok(!day_of_week.is_null() && has(&day_of_week, "dayOfWeek", weekday_of(parts))?)
}

/// `new Date(Date.UTC(year, month - 1, day)).getUTCDay()`.
fn weekday_of(parts: &ZonedParts) -> f64 {
    let t = time_clip(date_utc(parts.year, parts.month - 1.0, parts.day, 0.0, 0.0));
    ((t / 86_400_000.0).floor() + 4.0).rem_euclid(7.0)
}

fn add_minutes(parts: &ZonedParts, minutes: f64) -> ZonedParts {
    from_utc(utc_of(parts) + minutes * 60_000.0)
}

/// Advances the date and returns midnight, since everything finer has been ruled out.
fn add_days(parts: &ZonedParts, days: f64) -> ZonedParts {
    from_utc(date_utc(
        parts.year,
        parts.month - 1.0,
        parts.day + days,
        0.0,
        0.0,
    ))
}

fn start_of_next_month(parts: &ZonedParts) -> ZonedParts {
    from_utc(date_utc(parts.year, parts.month, 1.0, 0.0, 0.0))
}

/// Calendar arithmetic borrowed from `Date`, with no zone anywhere near it.
fn from_utc(ms: f64) -> ZonedParts {
    clipped_ms(ms).map_or(
        ZonedParts {
            year: f64::NAN,
            month: f64::NAN,
            day: f64::NAN,
            hour: f64::NAN,
            minute: f64::NAN,
        },
        |ms| parts_from_ms(ms, civil_from_days),
    )
}

fn compare(left: &ZonedParts, right: &ZonedParts) -> f64 {
    utc_of(left) - utc_of(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_resolve_as_icu_does() {
        for name in [
            "Europe/Berlin",
            "europe/berlin",
            "UTC",
            "+05:30",
            "-0800",
            "\u{2212}05",
            "IST",
            "systemv/ast4adt",
        ] {
            assert!(resolve_zone(name).is_some(), "{name}");
        }
        for name in [
            "Europe/Berln",
            "Factory",
            "Etc/Unknown",
            "+24:00",
            "+5",
            "GMT+5",
            " UTC",
            "Asia/\u{212A}olkata",
        ] {
            assert!(resolve_zone(name).is_none(), "{name}");
        }
    }

    #[test]
    fn icu_writes_era_years() {
        // -1e14 ms is 15 February 1200 BC (proleptic Gregorian), 14:13 UTC, as ICU formats it.
        let parts = zoned_parts(-1e14, "UTC").map(parts_value);
        assert_eq!(
            parts,
            Ok(json!({ "year": 1200, "month": 2, "day": 15, "hour": 14, "minute": 13 }))
        );
        assert_eq!(
            zoned_parts(f64::NAN, "UTC"),
            Err("RangeError: Invalid time value".into())
        );
    }

    #[test]
    fn system_v_zones_keep_the_1974_and_1975_winters() {
        // 1974-02-01 and 1975-03-01 were daylight time, 1975-04-01 was the rule's own.
        for (instant, offset) in [
            (129_000_000_000.0, -14_400_000.0),
            (160_000_000_000.0, -18_000_000.0),
            (163_000_000_000.0, -14_400_000.0),
        ] {
            assert_eq!(offset_at(instant, "SystemV/EST5EDT".into()), Ok(offset));
        }
        assert_eq!(
            offset_at(-2_200_000_000_000.0, "SystemV/EST5EDT".into()),
            Ok(-18_000_000.0)
        );
    }

    #[test]
    fn a_set_result_refuses_the_binary_wire() {
        let parsed = parse_cron_expression("0 8 * * *".into()).unwrap_or_default();
        assert!(
            serde_json::to_value(&parsed)
                .is_err_and(|e| e.to_string().starts_with("TypeError: the port returned "))
        );
        assert!(
            serde_json::to_string(&parsed)
                .is_ok_and(|text| text.contains(r#""hour":{"$set":[8]}"#))
        );
    }

    #[test]
    fn date_utc_reads_two_digit_years_as_1900s() {
        assert_eq!(date_utc(50.0, 0.0, 1.0, 0.0, 0.0), -631_152_000_000.0);
        assert!(date_utc(f64::NAN, 0.0, 1.0, 0.0, 0.0).is_nan());
    }

    #[test]
    fn sets_read_as_the_caller_sends_them() {
        let set = json!({ "$set": [0, 30] });
        assert_eq!(has(&Js::of(&set), "fields.minute", 30.0), Ok(true));
        let map = json!({ "$map": [[8, "x"]] });
        assert_eq!(has(&Js::of(&map), "fields.hour", 8.0), Ok(true));
        assert!(has(&Js::of(&json!([0])), "fields.minute", 0.0).is_err());
        let daily = compile_schedule(json!({ "kind": "daily", "hour": 8, "minute": 0 }))
            .unwrap_or_default()
            .0;
        let next = next_occurrence_after(
            daily["fields"].clone(),
            1_780_293_599_999.0,
            "Europe/Berlin".into(),
        );
        assert_eq!(next, Ok(json!(1_780_293_600_000_i64)));
    }

    #[test]
    fn cron_fields_keep_set_order_and_fold_sunday() {
        let parsed = parse_cron_expression("5,1,5 * * * 7,0".into())
            .unwrap_or_default()
            .0;
        assert_eq!(parsed["fields"]["minute"], json!({ "$set": [5, 1] }));
        assert_eq!(parsed["fields"]["dayOfWeek"], json!({ "$set": [0] }));
        assert_eq!(
            format_zoned_clock(1_772_802_000_000.0, "America/New_York".into()),
            Ok("08:00".into())
        );
    }
}
