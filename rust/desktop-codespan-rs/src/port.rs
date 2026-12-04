//! The Rust port of `apps/desktop/src/main/codeSpan.ts`: text as a markdown code span, and a
//! cut of a line of markdown that leaves no code span open (EO-830).
//!
//! A faithful translation. Every offset is a UTF-16 code unit, as JS indexes strings. The line
//! arrives and the cut leaves as a JSON value, so a cut that falls inside a surrogate pair hands
//! back the lone surrogate JS would, as a `$utf16` marker, rather than a replacement character.

#![forbid(unsafe_code)]

use serde_json::Value;

const TICK: u16 = b'`' as u16;

/// The UTF-16 code units of a string from JS, plain or `$utf16`-marked.
fn units_of(value: &Value) -> Result<Vec<u16>, String> {
    match value {
        Value::String(s) => Ok(s.encode_utf16().collect()),
        Value::Object(o) if o.len() == 1 => o
            .get("$utf16")
            .and_then(Value::as_array)
            .and_then(|units| {
                units
                    .iter()
                    .map(|u| u.as_u64().and_then(|u| u16::try_from(u).ok()))
                    .collect::<Option<Vec<u16>>>()
            })
            .ok_or_else(|| "cutKeepingCodeSpans: line is not a string".to_owned()),
        _ => Err("cutKeepingCodeSpans: line is not a string".to_owned()),
    }
}

/// A string for JS: plain when well-formed, a `$utf16` marker when it holds a lone surrogate.
fn string_of(units: &[u16]) -> Value {
    String::from_utf16(units).map_or_else(|_| serde_json::json!({ "$utf16": units }), Value::String)
}

/// Port of `codeSpan` (`apps/desktop/src/main/codeSpan.ts:25`).
pub fn code_span(text: String) -> Result<String, String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let line = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let longest = line.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    let edge = |c: Option<char>| matches!(c, Some('`' | ' '));
    let padded = if edge(line.chars().next()) || edge(line.chars().next_back()) {
        format!(" {line} ")
    } else {
        line
    };
    Ok(format!("{ticks}{padded}{ticks}"))
}

/// A `slice` argument as JS reads it: `ToIntegerOrInfinity`, negative from the end, clamped.
fn relative(index: f64, len: usize) -> usize {
    let n = if index.is_nan() { 0.0 } else { index.trunc() };
    #[expect(
        clippy::cast_precision_loss,
        reason = "string lengths are far below 2^53"
    )]
    let len_f = len as f64;
    let at = if n < 0.0 {
        (len_f + n).max(0.0)
    } else {
        n.min(len_f)
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=len above"
    )]
    let at = at as usize;
    at
}

/// `units.slice(start, end)`.
fn slice(units: &[u16], start: f64, end: f64) -> &[u16] {
    let (from, to) = (relative(start, units.len()), relative(end, units.len()));
    if from >= to { &[] } else { &units[from..to] }
}

/// `text.replace(/`+$/, "")`.
fn without_trailing_ticks(units: &[u16]) -> &[u16] {
    let keep = units.iter().rposition(|&u| u != TICK).map_or(0, |i| i + 1);
    &units[..keep]
}

#[expect(
    clippy::cast_precision_loss,
    reason = "string offsets are far below 2^53"
)]
fn num(n: usize) -> f64 {
    n as f64
}

/// Port of `cutKeepingCodeSpans` (`apps/desktop/src/main/codeSpan.ts:50`).
pub fn cut_keeping_code_spans(line: Value, limit: f64) -> Result<Value, String> {
    let units = units_of(&line)?;
    if num(units.len()) <= limit {
        return Ok(line);
    }
    let span = code_spans(&units)
        .into_iter()
        .find(|found| num(found.open) < limit && limit < num(found.end));
    let Some(span) = span else {
        return Ok(string_of(without_trailing_ticks(slice(&units, 0.0, limit))));
    };

    let fence = span.content_start - span.open;
    let end = (limit - num(fence)).min(num(span.content_end));
    let kept = without_trailing_ticks(slice(&units, num(span.content_start), end));
    if kept.iter().all(|&u| is_js_whitespace_unit(u)) {
        return Ok(string_of(without_trailing_ticks(slice(
            &units,
            0.0,
            num(span.open),
        ))));
    }
    let mut out = slice(&units, 0.0, num(span.content_start)).to_vec();
    out.extend_from_slice(kept);
    out.extend(std::iter::repeat_n(TICK, fence));
    Ok(string_of(&out))
}

/// Whether a UTF-16 code unit is whitespace to `String.prototype.trim`; every JS whitespace
/// character is in the BMP, so a lone surrogate is never one.
fn is_js_whitespace_unit(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(eo_js::is_js_whitespace)
}

/// Where a code span is in a line of markdown, in UTF-16 code units.
#[derive(Debug, PartialEq)]
struct Span {
    open: usize,
    content_start: usize,
    content_end: usize,
    end: usize,
}

/// Where each code span in a line of markdown is, as CommonMark reads it.
fn code_spans(line: &[u16]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < line.len() {
        let char = line[at];
        if char == u16::from(b'\\') {
            // An escaped backtick is a literal one, and opens nothing.
            at += 2;
            continue;
        }
        if char != TICK {
            at += 1;
            continue;
        }
        let fence = run_at(line, at);
        // The span closes at the next run of exactly as many backticks; with
        // none, the opening run is literal text.
        let mut close = at + fence;
        while close < line.len() {
            if line[close] == TICK {
                let run = run_at(line, close);
                if run == fence {
                    break;
                }
                close += run;
            } else {
                close += 1;
            }
        }
        if close >= line.len() {
            at += fence;
            continue;
        }
        spans.push(Span {
            open: at,
            content_start: at + fence,
            content_end: close,
            end: close + fence,
        });
        at = close + fence;
    }
    spans
}

fn run_at(line: &[u16], at: usize) -> usize {
    line[at..].iter().take_while(|&&u| u == TICK).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(line: &str, limit: f64) -> String {
        match cut_keeping_code_spans(Value::String(line.into()), limit).unwrap() {
            Value::String(s) => s,
            other => panic!("not a plain string: {other}"),
        }
    }

    #[test]
    fn a_cut_inside_a_surrogate_pair_keeps_the_lone_surrogate() {
        // "a😀b" is a, D83D, DE00, b: a cut at 2 leaves "a\uD83D", as JS does.
        let out = cut_keeping_code_spans(Value::String("a😀b".into()), 2.0).unwrap();
        assert_eq!(out, serde_json::json!({ "$utf16": [97, 0xD83D] }));
        // Inside a span: "`😀x`" cut at 3 keeps "`\uD83D`".
        let out = cut_keeping_code_spans(Value::String("`😀x` y".into()), 3.0).unwrap();
        assert_eq!(out, serde_json::json!({ "$utf16": [96, 0xD83D, 96] }));
        // A marked line comes back whole when it already fits.
        let marked = serde_json::json!({ "$utf16": [97, 0xD83D] });
        assert_eq!(cut_keeping_code_spans(marked.clone(), 5.0).unwrap(), marked);
    }

    #[test]
    fn fences_one_longer_than_the_longest_run() {
        assert_eq!(code_span("a``b".into()).unwrap(), "```a``b```");
        assert_eq!(code_span("`x".into()).unwrap(), "`` `x ``");
        assert_eq!(code_span("a\r\nb\rc\nd".into()).unwrap(), "`a b c d`");
        assert_eq!(code_span(String::new()).unwrap(), "");
    }

    #[test]
    fn cuts_close_an_open_span() {
        assert_eq!(cut("see `C:\\Users\\x` now", 10.0), "see `C:\\U`");
        assert_eq!(cut("see ``ab`` now", 5.0), "see ");
        assert_eq!(cut("plain text``", 11.0), "plain text");
        assert_eq!(cut("short", f64::INFINITY), "short");
        assert_eq!(cut("short", f64::NAN), "");
        assert_eq!(cut("abcdef", -2.0), "abcd");
    }

    #[test]
    fn spans_skip_escapes_and_unclosed_runs() {
        let units: Vec<u16> = "\\`a` `b`".encode_utf16().collect();
        assert_eq!(
            code_spans(&units),
            vec![Span {
                open: 3,
                content_start: 4,
                content_end: 5,
                end: 6
            }]
        );
    }
}
