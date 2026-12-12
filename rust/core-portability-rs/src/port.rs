//! The Rust port of `packages/core/src/portability.ts`: whether a module would survive being
//! exported to another machine (EO-80).
//!
//! A faithful translation of the over-eager text scan. The patterns are the original's, with
//! JS's meaning spelled out: `\b` is an ASCII word boundary, `\s` is JS whitespace (which has
//! U+FEFF and not U+0085), and `[\s\S]` is any character. Offsets are only ever turned into
//! line numbers, which UTF-8 byte offsets give the same as UTF-16 ones.

#![forbid(unsafe_code)]

use fancy_regex::{Captures, Regex};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;

/// JS `\s`.
const S: &str = r"[\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

fn pattern(source: &str) -> Result<Regex, String> {
    Regex::new(&source.replace("\\s", S)).map_err(|e| e.to_string())
}

/// `import ... from "x"`, `import "x"`, `export ... from "x"`, `import("x")`, each after a `\b`
/// that `match_all` checks. `[\s\S]+?\bfrom` is written `[\s\S]*?[^\w]from`: the character
/// before `from` is the last one `+?` took, and `\b` asks only that it is not a word character.
static PATTERNS: LazyLock<Result<Vec<Regex>, String>> = LazyLock::new(|| {
    [
        r#"import(?s:.)*?[^A-Za-z0-9_]from\s*["']([^"']+)["']"#,
        r#"import\s*["']([^"']+)["']"#,
        r#"export(?s:.)*?[^A-Za-z0-9_]from\s*["']([^"']+)["']"#,
        r#"import\s*\(\s*["']([^"']+)["']\s*\)"#,
    ]
    .into_iter()
    .map(pattern)
    .collect()
});

/// `/\bimport\s*\(/g` and `/^\s*(["'])[^"']*\1\s*\)/`.
static DYNAMIC: LazyLock<Result<(Regex, Regex), String>> = LazyLock::new(|| {
    Ok((
        pattern(r"import\s*\(")?,
        pattern(r#"^\s*(["'])[^"']*\1\s*\)"#)?,
    ))
});

/// `code.matchAll(/\b<pattern>/g)` for a pattern that opens with a word character: a match is
/// kept only where no ASCII word character precedes it, and the search moves on by one
/// character where one does, as the regex engine would.
fn match_all<'c>(re: &Regex, code: &'c str) -> Result<Vec<Captures<'c, str>>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(m) = re.captures_from_pos(code, at).map_err(|e| e.to_string())? {
        let Some(whole) = m.get(0) else { break };
        let before = code[..whole.start()].chars().next_back();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            at = whole.start()
                + code[whole.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
            continue;
        }
        at = whole.end();
        out.push(m);
    }
    Ok(out)
}

/// Builtins a module may not have, restated here rather than imported.
const BLOCKED_BUILTINS: &str =
    "node:child_process node:module node:worker_threads node:vm node:v8 node:inspector node:repl";

/// The builtins Node itself ships, as Electron 45's Node 24 has them, space-separated.
const NODE_BUILTINS: &str = concat!(
    "assert assert/strict async_hooks buffer child_process cluster console constants crypto ",
    "dgram diagnostics_channel dns dns/promises domain events fs fs/promises http http2 ",
    "https inspector inspector/promises module net os path path/posix path/win32 perf_hooks ",
    "process punycode querystring readline readline/promises repl sea sqlite stream ",
    "stream/consumers stream/promises stream/web string_decoder sys test test/reporters ",
    "timers timers/promises tls trace_events tty url util util/types v8 vm wasi ",
    "worker_threads zlib",
);

/// Whether a specifier names a builtin a module is allowed to have; the blocked set is matched
/// on the root.
fn permitted_builtin(specifier: &str) -> bool {
    let Some(bare) = specifier.strip_prefix("node:") else {
        return false;
    };
    let root = bare.split_once('/').map_or(bare, |(root, _)| root);
    let has = |list: &str, name: &str| list.split_whitespace().any(|each| each == name);
    has(NODE_BUILTINS, bare) && !has(BLOCKED_BUILTINS, &format!("node:{root}"))
}

/// The 1-based line an offset falls on.
fn line_at(code: &str, offset: usize) -> usize {
    code[..offset].matches('\n').count() + 1
}

/// Port of `portabilityWarnings` (`packages/core/src/portability.ts:152`).
pub fn portability_warnings(code: String) -> Result<Vec<Value>, String> {
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut seen: HashSet<(String, usize)> = HashSet::new();
    let mut note = |specifier: &str, line: usize| {
        if seen.insert((specifier.to_owned(), line)) {
            found.push((specifier.to_owned(), line));
        }
    };

    for pattern in PATTERNS.as_ref().map_err(Clone::clone)? {
        for m in match_all(pattern, &code)? {
            let (Some(whole), Some(specifier)) = (m.get(0), m.get(1)) else {
                continue;
            };
            let specifier = specifier.as_str();
            if permitted_builtin(specifier) {
                continue;
            }
            // The line of the *specifier*, not of the keyword that opened the match.
            let within = whole.as_str().rfind(specifier).unwrap_or(0);
            note(specifier, line_at(&code, whole.start() + within));
        }
    }

    // Any `import(` whose argument is not a single quoted literal closing immediately.
    let (opener, literal) = DYNAMIC.as_ref().map_err(Clone::clone)?;
    for m in match_all(opener, &code)? {
        let Some(m) = m.get(0) else { continue };
        if !literal
            .is_match(&code[m.end()..])
            .map_err(|e| e.to_string())?
        {
            note(
                "a specifier built while the module runs",
                line_at(&code, m.start()),
            );
        }
    }

    found.sort_by_key(|(_, line)| *line);
    Ok(found
        .into_iter()
        .map(|(specifier, line)| json!({ "specifier": specifier, "line": line }))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(code: &str) -> Vec<(String, u64)> {
        portability_warnings(code.to_owned())
            .unwrap_or_default()
            .iter()
            .map(|w| {
                (
                    w["specifier"].as_str().unwrap_or("").to_owned(),
                    w["line"].as_u64().unwrap_or(0),
                )
            })
            .collect()
    }

    #[test]
    fn builtins_and_packages() {
        assert_eq!(scan("import fs from \"node:fs\";"), vec![]);
        assert_eq!(
            scan("import x from 'node:inspector/promises';"),
            vec![("node:inspector/promises".into(), 1)]
        );
        assert_eq!(
            scan("\nimport \"dotenv/config\";"),
            vec![("dotenv/config".into(), 2)]
        );
        assert_eq!(scan("reimport \"x\";"), vec![]);
        assert_eq!(scan("import 'node:'"), vec![("node:".into(), 1)]);
        assert_eq!(
            scan("é_import \"x\"; éimport \"y\";"),
            vec![("y".into(), 1)]
        );
        assert_eq!(
            scan("import a\nfrom 'p'; import b_from 'q'"),
            vec![("p".into(), 2)]
        );
    }

    #[test]
    fn dynamic_imports() {
        assert_eq!(
            scan("a\nawait import(half + 'x');"),
            vec![("a specifier built while the module runs".into(), 2)]
        );
        assert_eq!(
            scan("await import(\u{FEFF}'pkg'\u{FEFF})"),
            vec![("pkg".into(), 1)]
        );
        assert_eq!(scan("import(\u{85}'pkg')").len(), 1);
    }
}
