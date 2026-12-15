//! The Rust port of `apps/desktop/src/main/skills/unifiedDiff.ts`: a unified diff of two
//! texts, line by line (EO-483).
//!
//! A faithful translation: the hunk arithmetic runs on `f64` as the original's does, so a
//! negative, fractional or non-finite `context` slices and indexes the edit script exactly as
//! `Array.prototype.slice` and `ops[start]` do in JS, failing where the original fails.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpKind {
    Same,
    Add,
    Remove,
}

struct Op<'s> {
    kind: OpKind,
    line: &'s str,
    a_index: usize,
    b_index: usize,
}

/// Port of `unifiedDiff` (`apps/desktop/src/main/skills/unifiedDiff.ts:15`).
pub fn unified_diff(
    before: String,
    after: String,
    names: Value,
    context: Option<f64>,
) -> Result<String, String> {
    let context = context.unwrap_or(3.0);
    let a = split_lines(&before);
    let b = split_lines(&after);
    let ops = diff_lines(&a, &b);
    let names = Js::of(&names);
    let mut out = vec![
        format!("--- {}", names.get("from")?.to_js_string()),
        format!("+++ {}", names.get("to")?.to_js_string()),
    ];

    // Indices into `ops` that change something; hunks gather around them.
    let changed: Vec<f64> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.kind != OpKind::Same)
        .map(|(index, _)| index as f64)
        .collect();
    let len = ops.len() as f64;
    let mut at = 0;
    while at < changed.len() {
        let start = js_max(0.0, changed[at] - context);
        let mut end = js_min(len, changed[at] + context + 1.0);
        while at + 1 < changed.len() && changed[at + 1] - context <= end {
            at += 1;
            end = js_min(len, changed[at] + context + 1.0);
        }
        at += 1;
        let slice = &ops[relative_index(start, ops.len())..]
            [..relative_index(end, ops.len()).saturating_sub(relative_index(start, ops.len()))];
        let first = element_at(&ops, start);
        let from_count = slice.iter().filter(|op| op.kind != OpKind::Add).count();
        let to_count = slice.iter().filter(|op| op.kind != OpKind::Remove).count();
        let Some(first) = first else {
            return Err("TypeError: Cannot read properties of undefined (reading 'aIndex')".into());
        };
        out.push(format!(
            "@@ -{},{from_count} +{},{to_count} @@",
            range_start(first.a_index, from_count),
            range_start(first.b_index, to_count)
        ));
        for op in slice {
            let sign = match op.kind {
                OpKind::Same => " ",
                OpKind::Add => "+",
                OpKind::Remove => "-",
            };
            out.push(format!("{sign}{}", op.line));
        }
    }
    Ok(format!("{}\n", out.join("\n")))
}

/// `Math.max(a, b)`: NaN when either is NaN.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min(a, b)`: NaN when either is NaN.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// A `slice` bound as `Array.prototype.slice` resolves it: truncated, NaN as 0, a negative
/// one counted from the end, clamped to the array.
fn relative_index(x: f64, len: usize) -> usize {
    let x = if x.is_nan() { 0.0 } else { x.trunc() };
    let len_f = len as f64;
    let r = if x < 0.0 {
        (len_f + x).max(0.0)
    } else {
        x.min(len_f)
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=len"
    )]
    let r = r as usize;
    r
}

/// `ops[index]` for a number index: only an integral one inside the array finds an element.
fn element_at<'o, 's>(ops: &'o [Op<'s>], index: f64) -> Option<&'o Op<'s>> {
    if index.fract() != 0.0 || index < 0.0 || index >= ops.len() as f64 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "integral and inside the array"
    )]
    ops.get(index as usize)
}

/// A hunk's 1-based start, which is the line before it when it covers no lines at all.
fn range_start(index: usize, count: usize) -> usize {
    if count == 0 { index } else { index + 1 }
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// The edit script from `a` to `b`, by a longest common subsequence. Each op carries where it
/// stands in both.
fn diff_lines<'s>(a: &[&'s str], b: &[&'s str]) -> Vec<Op<'s>> {
    let cols = b.len() + 1;
    let mut lcs = vec![0_u32; (a.len() + 1) * cols];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * cols + j] = if a[i] == b[j] {
                lcs[(i + 1) * cols + j + 1].wrapping_add(1)
            } else {
                lcs[(i + 1) * cols + j].max(lcs[i * cols + j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            ops.push(Op {
                kind: OpKind::Same,
                line: a[i],
                a_index: i,
                b_index: j,
            });
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[(i + 1) * cols + j] >= lcs[i * cols + j + 1])
        {
            // A removal before the addition that replaces it, as every diff reads.
            ops.push(Op {
                kind: OpKind::Remove,
                line: a[i],
                a_index: i,
                b_index: j,
            });
            i += 1;
        } else {
            ops.push(Op {
                kind: OpKind::Add,
                line: b[j],
                a_index: i,
                b_index: j,
            });
            j += 1;
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names() -> Value {
        json!({ "from": "a/x", "to": "b/x" })
    }

    #[test]
    fn identical_texts_give_only_headers() {
        let out = unified_diff("a\nb\n".into(), "a\nb\n".into(), names(), None);
        assert_eq!(out, Ok("--- a/x\n+++ b/x\n".into()));
    }

    #[test]
    fn a_replacement_removes_before_it_adds() {
        let out = unified_diff("a\nb\nc".into(), "a\nB\nc".into(), names(), None);
        assert_eq!(
            out,
            Ok("--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n".into())
        );
    }

    #[test]
    fn an_empty_side_starts_at_the_line_before() {
        let out = unified_diff(String::new(), "x".into(), names(), None);
        assert_eq!(out, Ok("--- a/x\n+++ b/x\n@@ -0,0 +1,1 @@\n+x\n".into()));
    }

    #[test]
    fn a_context_that_points_past_the_script_throws() {
        let out = unified_diff("a".into(), "b".into(), names(), Some(-1.0));
        assert!(out.is_err_and(|e| e.contains("reading 'aIndex'")));
        let out = unified_diff("a".into(), "b".into(), names(), Some(f64::NAN));
        assert!(out.is_err());
    }

    #[test]
    fn null_names_throw() {
        let out = unified_diff("a".into(), "b".into(), Value::Null, None);
        assert_eq!(
            out,
            Err("TypeError: Cannot read properties of null (reading 'from')".into())
        );
    }

    #[test]
    fn slice_bounds_follow_js() {
        assert_eq!(relative_index(-2.0, 5), 3);
        assert_eq!(relative_index(f64::NAN, 5), 0);
        assert_eq!(relative_index(9.5, 5), 5);
        assert_eq!(relative_index(1.7, 5), 1);
    }
}
