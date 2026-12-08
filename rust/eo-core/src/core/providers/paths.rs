//! Node's `path` on POSIX (`path.join`, `path.resolve`, `path.dirname`), as the TypeScript this
//! module ports builds its paths, and `localeCompare` as the ported channels approximate it. On
//! Windows the paths are Node's win32 ones (`crate::node_path`), as Electron's `path` was there.

use std::cmp::Ordering;

/// `path.normalize`: `.` and empty segments dropped, `..` taken back, a trailing separator kept
/// off; `.` for nothing.
pub fn normalize(path: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::normalize(path);
    }
    let absolute = path.starts_with('/');
    let mut kept: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if kept.last().is_some_and(|last| *last != "..") {
                    kept.pop();
                } else if !absolute {
                    kept.push("..");
                }
            }
            other => kept.push(other),
        }
    }
    let joined = kept.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

/// `path.join(...parts)`.
pub fn join(parts: &[&str]) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::join(parts);
    }
    let joined = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        return ".".to_owned();
    }
    normalize(&joined)
}

/// `path.resolve(base, target)`, with `base` already absolute.
pub fn resolve(base: &str, target: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::resolve(&[base, target]);
    }
    if target.starts_with('/') {
        normalize(target)
    } else {
        normalize(&format!("{base}/{target}"))
    }
}

/// `path.dirname(path)`.
pub fn dirname(path: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::dirname(path).to_owned();
    }
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".to_owned(),
        Some(at) => trimmed[..at].to_owned(),
        None if path.starts_with('/') => "/".to_owned(),
        None => ".".to_owned(),
    }
}

/// `path.extname(path)`: from the last `.` of the last segment, unless that is its first
/// character.
pub fn extname(path: &str) -> &str {
    if cfg!(windows) {
        return crate::node_path::win32::extname(path);
    }
    let base = path.rsplit('/').next().unwrap_or(path);
    match base.rfind('.') {
        Some(0) | None => "",
        Some(at) => &base[at..],
    }
}

// ── localeCompare ───────────────────────────────────────────────────
//
// `a.localeCompare(b)` in V8's default locale, as `rust/context-rs` approximates it — the copy
// `ported/connectors.rs` and `ported/pipelines.rs` each keep, folded at the flip: the ICU root
// collation (non-ignorable punctuation; letters by base, then accents, then case) for Latin,
// Greek, kana, Han, digits, ASCII punctuation and emoji.

const COMPOSED: [(char, &str, &str); 8] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{301}',
        "AEIOUYaeiouyΑΕΗΙΟΥΩαεηιουω",
        "ÁÉÍÓÚÝáéíóúýΆΈΉΊΌΎΏάέήίόύώ",
    ),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{307}', "I", "İ"),
    ('\u{308}', "AEIOUaeiouyΙΥιυ", "ÄËÏÖÜäëïöüÿΪΫϊϋ"),
    ('\u{30A}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

fn rank(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}

fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return;
    }
    if (0x300..=0x36F).contains(&cp) {
        let order = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + rank(i));
        out.push([0, order, COMMON]);
        return;
    }
    for (mark, bases, composed) in if c.is_ascii() { &[][..] } else { &COMPOSED } {
        if let Some(i) = composed.chars().position(|x| x == c) {
            weights(bases.chars().nth(i).unwrap_or(c), out);
            weights(*mark, out);
            return;
        }
    }
    if c == 'ß' {
        out.extend([[0x30_0000 + 18 * 2, COMMON, COMMON + 2]; 2]);
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let tertiary = match c {
        'ς' => COMMON + 2,
        _ if lower == c => COMMON,
        _ => COMMON + 1,
    };
    let lc = u32::from(lower);
    let primary = if lower.is_ascii_lowercase() {
        0x30_0000 + (lc - u32::from('a')) * 2
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + rank(i)
    } else if c == '$' {
        0x1F_0000
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x32_0000 + kana,
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp
    };
    out.push([primary, COMMON, tertiary]);
}

/// `a.localeCompare(b)`.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return a.cmp(b);
    }
    let elements = |s: &str| {
        let mut out = Vec::new();
        s.chars().for_each(|c| weights(c, &mut out));
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        if order.is_ne() {
            return order;
        }
    }
    Ordering::Equal
}

/// `a.localeCompare(b, "en", { numeric: true })` (`runs:summary`'s groups, W8 C2): as
/// [`locale_compare`], but each run of ASCII digits is one primary weight by its value (its
/// leading zeros dropped), so `EO-9` comes before `EO-10`; digits still before letters.
pub fn locale_compare_numeric(a: &str, b: &str) -> Ordering {
    let elements = |s: &str| {
        let mut out = Vec::new();
        let mut digits = String::new();
        let flush = |digits: &mut String, out: &mut Vec<[u32; 3]>| {
            if digits.is_empty() {
                return;
            }
            let value = digits.trim_start_matches('0');
            let value = if value.is_empty() { "0" } else { value };
            let length = u32::try_from(value.len()).unwrap_or(u32::MAX).min(0xFFFF);
            out.push([0x20_0000 + 0x100 + length, COMMON, COMMON]);
            for digit in value.bytes() {
                out.push([0x20_0000 + u32::from(digit - b'0'), COMMON, COMMON]);
            }
            digits.clear();
        };
        for c in s.chars() {
            if c.is_ascii_digit() {
                digits.push(c);
            } else {
                flush(&mut digits, &mut out);
                weights(c, &mut out);
            }
        }
        flush(&mut digits, &mut out);
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        if order.is_ne() {
            return order;
        }
    }
    Ordering::Equal
}

/// `a < b ? -1 : a > b ? 1 : 0` on strings: UTF-16 code unit order.
pub fn code_unit_compare(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
