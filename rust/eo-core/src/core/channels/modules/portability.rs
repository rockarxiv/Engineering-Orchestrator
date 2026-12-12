//! `portabilityWarnings(code)` (`packages/core/src/portability.ts`, EO-80): the imports a module
//! has that would not survive being exported to another machine.
//!
//! `rust/core-portability-rs`'s port, on the `regex` crate the core already has rather than
//! `fancy-regex`, which is not in the lock: the one backreference (`(["'])[^"']*\1`) is written
//! as its two alternatives, and the rest of the patterns are the same. Offsets only ever become
//! line numbers, which UTF-8 byte offsets give the same as UTF-16 ones.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Value, json};

/// JS `\s`.
const S: &str = r"[\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

fn pattern(source: &str) -> Regex {
    Regex::new(&source.replace("\\s", S)).expect("the portability patterns compile")
}

/// `import ... from "x"`, `import "x"`, `export ... from "x"`, `import("x")`, each after a `\b`
/// that [`match_all`] checks. `[\s\S]+?\bfrom` is written `[\s\S]*?[^\w]from`: the character
/// before `from` is the last one `+?` took, and `\b` asks only that it is not a word character.
static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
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

/// `/\bimport\s*\(/g`, and `/^\s*(["'])[^"']*\1\s*\)/` with the backreference spelled out.
static DYNAMIC: LazyLock<(Regex, Regex)> = LazyLock::new(|| {
    (
        pattern(r"import\s*\("),
        pattern(r#"^\s*(?:"[^"']*"|'[^"']*')\s*\)"#),
    )
});

/// `code.matchAll(/\b<pattern>/g)` for a pattern that opens with a word character: a match is
/// kept only where no ASCII word character precedes it, and the search moves on by one
/// character where one does, as the regex engine would.
fn match_all<'c>(re: &Regex, code: &'c str) -> Vec<Captures<'c>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at <= code.len() {
        let Some(found) = re.captures_at(code, at) else {
            break;
        };
        let Some(whole) = found.get(0) else { break };
        let before = code[..whole.start()].chars().next_back();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            at = whole.start()
                + code[whole.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
            continue;
        }
        at = whole.end().max(whole.start() + 1);
        out.push(found);
    }
    out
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

/// `portabilityWarnings(code)`: `{ specifier, line }` for each import this machine's module
/// host would refuse elsewhere, by line.
pub fn portability_warnings(code: &str) -> Vec<Value> {
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut note = |specifier: &str, line: usize| {
        if !found
            .iter()
            .any(|(held, at)| held == specifier && *at == line)
        {
            found.push((specifier.to_owned(), line));
        }
    };
    for pattern in PATTERNS.iter() {
        for m in match_all(pattern, code) {
            let (Some(whole), Some(specifier)) = (m.get(0), m.get(1)) else {
                continue;
            };
            let specifier = specifier.as_str();
            if permitted_builtin(specifier) {
                continue;
            }
            // The line of the *specifier*, not of the keyword that opened the match.
            let within = whole.as_str().rfind(specifier).unwrap_or(0);
            note(specifier, line_at(code, whole.start() + within));
        }
    }
    // Any `import(` whose argument is not a single quoted literal closing immediately.
    let (opener, literal) = &*DYNAMIC;
    for m in match_all(opener, code) {
        let Some(m) = m.get(0) else { continue };
        if !literal.is_match(&code[m.end()..]) {
            note(
                "a specifier built while the module runs",
                line_at(code, m.start()),
            );
        }
    }
    found.sort_by_key(|(_, line)| *line);
    found
        .into_iter()
        .map(|(specifier, line)| json!({ "specifier": specifier, "line": line }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_and_a_built_specifier_are_flagged_and_a_builtin_is_not() {
        let code = "import fs from \"node:fs\";\nimport x from 'left-pad';\nconst m = await import(name);\nconst n = await import('./ok.js');\n";
        assert_eq!(
            portability_warnings(code),
            vec![
                json!({ "specifier": "left-pad", "line": 2 }),
                json!({ "specifier": "a specifier built while the module runs", "line": 3 }),
                json!({ "specifier": "./ok.js", "line": 4 }),
            ]
        );
        assert!(portability_warnings("import cp from 'node:child_process';").len() == 1);
    }
}
