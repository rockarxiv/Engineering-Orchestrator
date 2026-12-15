//! `modules/testCoverage.ts` (EO-353): what share of a module's code its test cases ran, from the
//! block coverage V8 reports for each case. Offsets are UTF-16 units, as V8 and JavaScript count
//! them, so the code is read as its units here too.

use serde_json::{Value, json};

/// One range V8 reports: `[startOffset, endOffset)` ran `count` times.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub start: f64,
    pub end: f64,
    pub count: f64,
}

/// One function's ranges, the first its whole body.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub ranges: Vec<Range>,
    pub is_block_coverage: bool,
}

/// `asCoverage(value)`: a case's report held to V8's shape, or `None` where it is not one.
pub fn as_coverage(value: &Value) -> Option<Vec<Function>> {
    let mut functions = Vec::new();
    for entry in value.as_array()? {
        let entry = entry.as_object()?;
        let mut ranges = Vec::new();
        for range in entry.get("ranges")?.as_array()? {
            let range = range.as_object()?;
            ranges.push(Range {
                start: range.get("startOffset")?.as_f64()?,
                end: range.get("endOffset")?.as_f64()?,
                count: range.get("count")?.as_f64()?,
            });
        }
        functions.push(Function {
            ranges,
            is_block_coverage: entry.get("isBlockCoverage") == Some(&Value::Bool(true)),
        });
    }
    Some(functions)
}

/// `Math.round(x)`, for the non-negative figures here: halves up.
fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `percentOf(covered, total, measured)`: one decimal place; nothing to measure is 100% of a
/// run that measured, 0% of one that did not.
fn percent_of(covered: usize, total: usize, measured: bool) -> f64 {
    if total == 0 {
        return if measured { 100.0 } else { 0.0 };
    }
    js_round(covered as f64 / total as f64 * 1000.0) / 10.0
}

/// A `Float64Array` index: an offset in range, else `None`.
fn index(offset: f64, length: usize) -> usize {
    if offset <= 0.0 {
        0
    } else if offset >= length as f64 {
        length
    } else {
        offset as usize
    }
}

/// `characterCounts(length, functions)`: how many times each unit ran, the innermost range
/// written last (widest first, ties in report order).
pub fn character_counts(length: usize, functions: &[Function]) -> Vec<f64> {
    let mut counts = vec![0.0; length];
    let mut ranges: Vec<&Range> = functions
        .iter()
        .flat_map(|function| function.ranges.iter())
        .filter(|range| range.end > range.start)
        .collect();
    // A stable sort, widest first: ties keep their order.
    ranges.sort_by(|a, b| {
        (b.end - b.start)
            .partial_cmp(&(a.end - a.start))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for range in ranges {
        let from = index(range.start, length);
        let to = index(range.end.min(length as f64), length);
        for slot in counts.iter_mut().take(to).skip(from) {
            *slot = range.count;
        }
    }
    counts
}

/// JavaScript's `/\s/` on one UTF-16 unit.
fn is_space(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(crate::ported::is_js_space)
}

fn is_word(unit: u16) -> bool {
    char::from_u32(u32::from(unit))
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

const KEYWORDS_BEFORE_REGEX: [&str; 13] = [
    "return", "typeof", "case", "do", "else", "in", "of", "new", "delete", "void", "throw",
    "yield", "await",
];

/// `commentMask(code)`: 1 for each unit inside a comment, found by a scan that steps over
/// strings, templates and regular expression literals as a tokenizer would.
pub fn comment_mask(code: &[u16]) -> Vec<u8> {
    let length = code.len();
    let mut mask = vec![0_u8; length];
    let mut templates: Vec<i64> = Vec::new();
    let mut depth: i64 = 0;
    let mut previous: Vec<u16> = Vec::new();
    let mut at = 0_usize;
    let unit = |c: char| c as u16;

    let regex_may_follow = |previous: &[u16]| -> bool {
        if previous.is_empty() {
            return true;
        }
        if previous.iter().any(|each| {
            char::from_u32(u32::from(*each)).is_some_and(|c| "(,=:[!&|?{};+-*%<>~^".contains(c))
        }) {
            return true;
        }
        let word = String::from_utf16_lossy(previous);
        KEYWORDS_BEFORE_REGEX.contains(&word.as_str())
    };

    // `skipTemplate()`: past the template's end, or into a `${`, whose depth is kept.
    let skip_template = |at: &mut usize, templates: &mut Vec<i64>, depth: i64| {
        while *at < length {
            let char = code[*at];
            if char == unit('\\') {
                *at += 2;
                continue;
            }
            if char == unit('`') {
                *at += 1;
                return;
            }
            if char == unit('$') && code.get(*at + 1) == Some(&unit('{')) {
                *at += 2;
                templates.push(depth);
                return;
            }
            *at += 1;
        }
    };

    while at < length {
        let char = code[at];
        let next = code.get(at + 1).copied();
        if char == unit('/') && next == Some(unit('/')) {
            let stop = (at..length)
                .find(|&each| {
                    let c = code[each];
                    c == unit('\n') || c == unit('\r') || c == 0x2028 || c == 0x2029
                })
                .unwrap_or(length);
            mask[at..stop].fill(1);
            at = stop;
            continue;
        }
        if char == unit('/') && next == Some(unit('*')) {
            let close = (at + 2..length.saturating_sub(1))
                .find(|&each| code[each] == unit('*') && code[each + 1] == unit('/'));
            let stop = close.map_or(length, |close| close + 2);
            mask[at..stop].fill(1);
            at = stop;
            continue;
        }
        if char == unit('"') || char == unit('\'') {
            at += 1;
            while at < length && code[at] != char && code[at] != unit('\n') {
                at += if code[at] == unit('\\') { 2 } else { 1 };
            }
            at += 1;
            previous = vec![unit('a')];
            continue;
        }
        if char == unit('`') {
            at += 1;
            skip_template(&mut at, &mut templates, depth);
            previous = vec![unit('a')];
            continue;
        }
        if char == unit('/') && regex_may_follow(&previous) {
            let mut in_class = false;
            at += 1;
            while at < length && code[at] != unit('\n') {
                let inside = code[at];
                if inside == unit('\\') {
                    at += 2;
                    continue;
                }
                if inside == unit('[') {
                    in_class = true;
                } else if inside == unit(']') {
                    in_class = false;
                } else if inside == unit('/') && !in_class {
                    break;
                }
                at += 1;
            }
            at += 1;
            previous = vec![unit('a')];
            continue;
        }
        if char == unit('{') {
            depth += 1;
        }
        if char == unit('}') {
            if templates.last() == Some(&depth) {
                templates.pop();
                at += 1;
                skip_template(&mut at, &mut templates, depth);
                previous = vec![unit('a')];
                continue;
            }
            depth -= 1;
        }
        if is_space(char) {
            at += 1;
            continue;
        }
        if is_word(char) {
            let mut end = at;
            while end < length && is_word(code[end]) {
                end += 1;
            }
            previous = code[at..end].to_vec();
            at = end;
            continue;
        }
        previous = vec![char];
        at += 1;
    }
    mask
}

/// `lineSpans(code)`: each line's `[start, end)`, at `\n`, `\r`, `\r\n`, U+2028 and U+2029.
fn line_spans(code: &[u16]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < code.len() {
        let char = code[at];
        if char == u16::from(b'\n') || char == u16::from(b'\r') || char == 0x2028 || char == 0x2029
        {
            spans.push((start, at));
            if char == u16::from(b'\r') && code.get(at + 1) == Some(&u16::from(b'\n')) {
                at += 1;
            }
            start = at + 1;
        }
        at += 1;
    }
    spans.push((start, code.len()));
    spans
}

/// `/^[{}()[\];,]$/`.
fn punctuation_only(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(|c| "{}()[];,".contains(c))
}

fn figure(covered: usize, total: usize, measured: bool) -> Value {
    json!({
        "covered": covered,
        "total": total,
        "percent": crate::ported::js::number(percent_of(covered, total, measured)),
    })
}

/// `lineFigure(code, perCase)`: a line counts where it holds more than punctuation outside a
/// comment, and is covered where any case ran a unit of it.
fn line_figure(code: &[u16], per_case: &[Vec<f64>]) -> Value {
    let comments = comment_mask(code);
    let mut covered = 0;
    let mut total = 0;
    for (start, end) in line_spans(code) {
        let mut counted = false;
        let mut ran = false;
        for at in start..end {
            let char = code[at];
            if comments[at] == 1 || is_space(char) {
                continue;
            }
            if !punctuation_only(char) {
                counted = true;
            }
            if !ran
                && per_case
                    .iter()
                    .any(|counts| counts.get(at).copied().unwrap_or(0.0) > 0.0)
            {
                ran = true;
            }
        }
        if !counted {
            continue;
        }
        total += 1;
        if ran {
            covered += 1;
        }
    }
    figure(covered, total, !per_case.is_empty())
}

/// `branchFigure(code, reports, perCase)`: every function but the module's top level, and every
/// block of a function V8 counted by blocks, covered where any case ran it.
fn branch_figure(code_length: usize, reports: &[Vec<Function>], per_case: &[Vec<f64>]) -> Value {
    // A `Map` keeps its first insertion's place; a later `set` changes only the value.
    let mut branches: Vec<((u64, u64), f64)> = Vec::new();
    let mut reported: Vec<Vec<((u64, u64), f64)>> = vec![Vec::new(); reports.len()];
    let key = |range: &Range| (range.start.to_bits(), range.end.to_bits());
    let set = |list: &mut Vec<((u64, u64), f64)>, key: (u64, u64), value: f64| match list
        .iter_mut()
        .find(|(held, _)| *held == key)
    {
        Some(entry) => entry.1 = value,
        None => list.push((key, value)),
    };
    for (index, functions) in reports.iter().enumerate() {
        for function in functions {
            let Some((first, blocks)) = function.ranges.split_first() else {
                continue;
            };
            let top_level = first.start == 0.0 && first.end >= code_length as f64;
            let mut candidates: Vec<&Range> = Vec::new();
            if !top_level {
                candidates.push(first);
            }
            if function.is_block_coverage {
                candidates.extend(blocks);
            }
            for range in candidates {
                set(&mut branches, key(range), range.start);
                set(&mut reported[index], key(range), range.count);
            }
        }
    }
    let mut covered = 0;
    for (held, start) in &branches {
        let ran = reported.iter().enumerate().any(|(index, counts)| {
            let count = counts
                .iter()
                .find(|(key, _)| key == held)
                .map(|(_, count)| *count)
                .or_else(|| {
                    (*start >= 0.0 && start.fract() == 0.0)
                        .then(|| per_case[index].get(*start as usize).copied())
                        .flatten()
                })
                .unwrap_or(0.0);
            count > 0.0
        });
        if ran {
            covered += 1;
        }
    }
    figure(covered, branches.len(), !reports.is_empty())
}

/// `moduleCoverage(code, reports)`: `{ lines, branches }`.
pub fn module_coverage(code: &str, reports: &[Vec<Function>]) -> Value {
    let code: Vec<u16> = code.encode_utf16().collect();
    let per_case: Vec<Vec<f64>> = reports
        .iter()
        .map(|functions| character_counts(code.len(), functions))
        .collect();
    json!({
        "lines": line_figure(&code, &per_case),
        "branches": branch_figure(code.len(), reports, &per_case),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn comments_are_masked_and_strings_and_regexes_are_not_comments() {
        let code = "a = '//'; // note\nb = /\\/*x/; /* c */ d";
        let mask = comment_mask(&units(code));
        let masked: String = code
            .chars()
            .zip(mask)
            .filter(|(_, bit)| *bit == 1)
            .map(|(c, _)| c)
            .collect();
        assert_eq!(masked, "// note/* c */");
    }

    #[test]
    fn nothing_measured_is_zero_and_nothing_to_measure_is_a_hundred() {
        let empty = module_coverage("", &[]);
        assert_eq!(empty["lines"]["percent"], json!(0));
        let ran = module_coverage(
            "{\n}",
            &[vec![Function {
                ranges: vec![Range {
                    start: 0.0,
                    end: 3.0,
                    count: 1.0,
                }],
                is_block_coverage: false,
            }]],
        );
        assert_eq!(
            ran["lines"],
            json!({ "covered": 0, "total": 0, "percent": 100 })
        );
    }

    #[test]
    fn a_line_is_covered_where_a_case_ran_it() {
        let code = "export default async (ctx) => {\n  if (x) {\n    y();\n  }\n};";
        let length = code.encode_utf16().count() as f64;
        let report = vec![Function {
            ranges: vec![
                Range {
                    start: 0.0,
                    end: length,
                    count: 1.0,
                },
                Range {
                    start: 41.0,
                    end: 54.0,
                    count: 0.0,
                },
            ],
            is_block_coverage: true,
        }];
        let coverage = module_coverage(code, &[report]);
        assert_eq!(coverage["lines"]["total"], json!(3));
        assert_eq!(coverage["lines"]["covered"], json!(2));
        assert_eq!(coverage["lines"]["percent"], json!(66.7));
        assert_eq!(
            coverage["branches"],
            json!({ "covered": 0, "total": 1, "percent": 0 })
        );
    }
}
