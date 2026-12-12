//! The Rust port of `apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/`:
//! matching an index path against a filename pattern (`fileMatch.ts`), and reading what
//! CodeWiki printed (`output.ts`). The provider, which spawns the binary, stays in TypeScript.
//!
//! The patterns are JS regexes without the `u` flag, and three of their rules differ from
//! Rust's: `\s` is JS's own set (`JS_SPACE`), `\b` is ASCII, and `^`, `$` and `.` know four
//! line terminators where Rust knows `\n`. So the output is read through `js_lines`, which
//! spells every terminator as `\n` (no capture can hold one), and a glob is matched over code
//! units (`code_units`), since a JS `?` is one UTF-16 unit and not one character.

#![forbid(unsafe_code)]

use eo_js::{is_js_whitespace, number_value};
use regex::Regex;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::sync::LazyLock;

/// JS `\s`: WhiteSpace and LineTerminator.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// What JS `.` does not match.
const NOT_LINE_END: &str = r"[^\n\r\x{2028}\x{2029}]";

// recorded-literal: the constant LONGEST_PATTERN from fileMatch.ts
const LONGEST_PATTERN: usize = 200;

type Pattern = LazyLock<Result<Regex, regex::Error>>;

/// A JS pattern spelled for Rust: `\s` and `\S` as JS's sets, `\b` as ASCII.
fn js_regex(source: &str) -> Result<Regex, regex::Error> {
    Regex::new(
        &source
            .replace(r"\s", &format!("[{JS_SPACE}]"))
            .replace(r"\S", &format!("[^{JS_SPACE}]"))
            .replace(r"\b", r"(?-u:\b)"),
    )
}

/// `/^CodeWiki Index Status\s*$/m`
static STATUS_SIGNATURE: Pattern = LazyLock::new(|| js_regex(r"(?m)^CodeWiki Index Status\s*$"));
/// `/^Sync complete:\s*(\d+) added,\s*(\d+) modified,\s*(\d+) removed\b/m`
static SYNC_SUMMARY: Pattern = LazyLock::new(|| {
    js_regex(r"(?m)^Sync complete:\s*([0-9]+) added,\s*([0-9]+) modified,\s*([0-9]+) removed\b")
});
/// `/^Nothing to sync\b/m`
static NOTHING_TO_SYNC: Pattern = LazyLock::new(|| js_regex(r"(?m)^Nothing to sync\b"));
/// `/^codewiki (\d{1,4}\.\d{1,4}\.\d{1,4})$/`
static VERSION_ANSWER: Pattern =
    LazyLock::new(|| js_regex(r"^codewiki ([0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4})$"));
/// `/^[0-9a-f]{7,64}$/`
static COMMIT_SHA: Pattern = LazyLock::new(|| js_regex(r"^[0-9a-f]{7,64}$"));
/// `/^KIND\s+LANGUAGE\s+NAME\s+LOCATION\s*$/m`
static QUERY_HEADER: Pattern =
    LazyLock::new(|| js_regex(r"(?m)^KIND\s+LANGUAGE\s+NAME\s+LOCATION\s*$"));
/// `/^No matches\.\s*$/m`
static QUERY_FOUND_NOTHING: Pattern = LazyLock::new(|| js_regex(r"(?m)^No matches\.\s*$"));
/// `/^(?:\S+)\s+(?:\S+)\s+(\S+)\s+(\S.*):\d+$/`
static QUERY_ROW: Pattern =
    LazyLock::new(|| js_regex(r"^(?:\S+)\s+(?:\S+)\s+(\S+)\s+(\S.*):[0-9]+$"));
/// `/^LANGUAGE\s+SIZE\s+NODES\s+PATH\s*$/m`
static FILES_HEADER: Pattern =
    LazyLock::new(|| js_regex(r"(?m)^LANGUAGE\s+SIZE\s+NODES\s+PATH\s*$"));
/// `/^No files indexed\.\s*$/m`
static FILES_FOUND_NOTHING: Pattern = LazyLock::new(|| js_regex(r"(?m)^No files indexed\.\s*$"));
/// `/^(?:\S+)\s+\d+\s+\d+\s+(\S.*?)\s*$/`
static FILES_ROW: Pattern = LazyLock::new(|| js_regex(r"^(?:\S+)\s+[0-9]+\s+[0-9]+\s+(\S.*?)\s*$"));
/// `DIAGNOSTICS`, in order: each pattern is `/…/i`, which without `u` folds ASCII only.
static DIAGNOSTICS: LazyLock<Vec<(Result<Regex, regex::Error>, &str)>> = LazyLock::new(|| {
    [
        (
            r"(?i-u)\bno index found\b",
            "CodeWiki reports there is no index in that directory yet.",
        ),
        (
            r"(?i-u)\balready initiali[sz]ed\b",
            "CodeWiki reports an index directory is already there.",
        ),
        (
            r"(?i-u)\bindexing failed\b",
            "CodeWiki reports that indexing failed and may have left the index incomplete.",
        ),
        (
            r"(?i-u)\bno source files? to index\b",
            "CodeWiki reports the checkout holds nothing it can index.",
        ),
    ]
    .into_iter()
    .map(|(source, meaning)| (js_regex(source), meaning))
    .collect()
});

fn pattern(p: &'static Pattern) -> Result<&'static Regex, String> {
    p.as_ref().map_err(|e| format!("SyntaxError: {e}"))
}

/// The text with every JS line terminator spelled `\n`, so Rust's `^`, `$` and `.` agree.
fn js_lines(text: &str) -> Cow<'_, str> {
    if text.contains(['\r', '\u{2028}', '\u{2029}']) {
        Cow::Owned(text.replace(['\r', '\u{2028}', '\u{2029}'], "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// The text with each UTF-16 code unit as one char: a surrogate half of an astral
/// character becomes a private-use char of its own, so a regex counts as JS does.
fn code_units(text: &str) -> String {
    text.encode_utf16()
        .map(|unit| match char::from_u32(u32::from(unit)) {
            Some(c) => c,
            None => char::from_u32(0x10_0000 + u32::from(unit) - 0xD800).unwrap_or('\u{FFFD}'),
        })
        .collect()
}

/// `asRegExp`: the glob as an anchored regex over code units, or `None`.
fn as_reg_exp(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() || pattern.chars().count() > LONGEST_PATTERN {
        return None;
    }
    let mut source = String::from("^");
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let (token, rewritten) = if rest.starts_with("**/") {
            ("**/", format!("(?:{NOT_LINE_END}*/)?"))
        } else if rest.starts_with("**") {
            ("**", format!("{NOT_LINE_END}*"))
        } else if c == '*' {
            ("*", "[^/]*".to_owned())
        } else if c == '?' {
            ("?", "[^/]".to_owned())
        } else {
            (&rest[..c.len_utf8()], regex::escape(&rest[..c.len_utf8()]))
        };
        source.push_str(&rewritten);
        rest = &rest[token.len()..];
    }
    source.push('$');
    Regex::new(&source).ok()
}

/// `filenameOf`: the last segment of a path.
fn filename_of(path: &str) -> &str {
    path.rfind('/').map_or(path, |at| &path[at + 1..])
}

/// Port of `matchesFilePattern` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/fileMatch.ts:108`).
pub fn matches_file_pattern(path: String, pattern: String) -> Result<bool, String> {
    let wanted = code_units(&pattern.replace('\\', "/"));
    let wanted = wanted.strip_prefix("./").unwrap_or(&wanted);
    let Some(expression) = as_reg_exp(wanted) else {
        return Ok(false);
    };
    let normalised = code_units(&path.replace('\\', "/"));
    let normalised = normalised.strip_prefix("./").unwrap_or(&normalised);
    Ok(if wanted.contains('/') {
        expression.is_match(normalised)
    } else {
        expression.is_match(filename_of(normalised))
    })
}

/// `count`'s `^\s*LABEL:\s+(\d+)\s*$`, multiline, for each label it is asked about.
static COUNTS: LazyLock<Vec<(&str, Result<Regex, regex::Error>)>> = LazyLock::new(|| {
    ["Files", "Nodes", "Edges"]
        .into_iter()
        .map(|label| {
            (
                label,
                js_regex(&format!(r"(?m)^\s*{label}:\s+([0-9]+)\s*$")),
            )
        })
        .collect()
});

/// `count`
fn count(stdout: &str, label: &str) -> Result<Option<f64>, String> {
    let Some((_, expression)) = COUNTS.iter().find(|(known, _)| *known == label) else {
        return Ok(None);
    };
    let expression = expression
        .as_ref()
        .map_err(|e| format!("SyntaxError: {e}"))?;
    Ok(expression
        .captures(&js_lines(stdout))
        .and_then(|found| found.get(1).map(|m| eo_js::string_to_number(m.as_str()))))
}

/// Port of `readIndexReport` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:84`).
pub fn read_index_report(stdout: String) -> Result<Value, String> {
    if !pattern(&STATUS_SIGNATURE)?.is_match(&js_lines(&stdout)) {
        return Ok(Value::Null);
    }
    let files = count(&stdout, "Files")?;
    let nodes = count(&stdout, "Nodes")?;
    let edges = count(&stdout, "Edges")?;
    let (Some(files), Some(nodes), Some(edges)) = (files, nodes, edges) else {
        return Ok(Value::Null);
    };
    Ok(
        json!({ "files": number_value(files), "nodes": number_value(nodes), "edges": number_value(edges) }),
    )
}

/// Port of `readSyncReport` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:101`).
pub fn read_sync_report(stdout: String) -> Result<Value, String> {
    let text = js_lines(&stdout);
    if let Some(summary) = pattern(&SYNC_SUMMARY)?.captures(&text) {
        let read = |i| {
            summary
                .get(i)
                .map_or(f64::NAN, |m| eo_js::string_to_number(m.as_str()))
        };
        let (added, modified, removed) = (read(1), read(2), read(3));
        return Ok(json!({
            "added": number_value(added),
            "modified": number_value(modified),
            "removed": number_value(removed),
            "changedFileCount": number_value(added + modified + removed),
        }));
    }
    if pattern(&NOTHING_TO_SYNC)?.is_match(&text) {
        return Ok(json!({ "added": 0, "modified": 0, "removed": 0, "changedFileCount": 0 }));
    }
    Ok(Value::Null)
}

/// Port of `readVersion` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:155`).
pub fn read_version(stdout: String) -> Result<Value, String> {
    Ok(pattern(&VERSION_ANSWER)?
        .captures(trim(&stdout))
        .and_then(|found| found.get(1))
        .map_or(Value::Null, |m| json!(m.as_str())))
}

/// Port of `readCommitSha` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:176`).
pub fn read_commit_sha(stdout: String) -> Result<Value, String> {
    Ok(pattern(&COMMIT_SHA)?
        .find(trim(&stdout))
        .map_or(Value::Null, |m| json!(m.as_str())))
}

/// `rowsOf`: each line, end-trimmed, that reads as a row.
fn rows_of(stdout: &str, row: &Regex, name: usize, path: usize) -> Value {
    let found: Vec<Value> = stdout
        .split('\n')
        .filter_map(|line| {
            let line = js_lines(line.trim_end_matches(is_js_whitespace)).into_owned();
            let found = row.captures(&line)?;
            let text = |i: usize| found.get(i).map_or("", |m| m.as_str()).to_owned();
            Some(json!({ "name": text(name), "path": text(path) }))
        })
        .collect();
    Value::Array(found)
}

/// Port of `readSymbolListing` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:270`).
pub fn read_symbol_listing(stdout: String) -> Result<Value, String> {
    let text = js_lines(&stdout);
    if pattern(&QUERY_FOUND_NOTHING)?.is_match(&text) {
        return Ok(json!([]));
    }
    if !pattern(&QUERY_HEADER)?.is_match(&text) {
        return Ok(Value::Null);
    }
    Ok(rows_of(&stdout, pattern(&QUERY_ROW)?, 1, 2))
}

/// Port of `readFileListing` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:286`).
pub fn read_file_listing(stdout: String) -> Result<Value, String> {
    let text = js_lines(&stdout);
    if pattern(&FILES_FOUND_NOTHING)?.is_match(&text) {
        return Ok(json!([]));
    }
    if !pattern(&FILES_HEADER)?.is_match(&text) {
        return Ok(Value::Null);
    }
    Ok(rows_of(&stdout, pattern(&FILES_ROW)?, 1, 1))
}

/// `countLines`: lines with something other than whitespace on them.
fn count_lines(text: &str) -> usize {
    text.split('\n')
        .filter(|line| !trim(line).is_empty())
        .count()
}

/// `lines`
fn lines(count: usize) -> String {
    if count == 1 {
        "1 line".to_owned()
    } else {
        format!("{count} lines")
    }
}

/// Port of `explainOutput` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/output.ts:340`).
pub fn explain_output(stdout: String, stderr: String) -> Result<String, String> {
    for (expression, meaning) in DIAGNOSTICS.iter() {
        let expression = expression
            .as_ref()
            .map_err(|e| format!("SyntaxError: {e}"))?;
        if expression.is_match(&stderr) || expression.is_match(&stdout) {
            return Ok((*meaning).to_owned());
        }
    }
    let complaints = count_lines(&stderr);
    if complaints > 0 {
        return Ok(format!(
            "It printed {} on stderr that EO does not recognise.",
            lines(complaints)
        ));
    }
    let spoke = count_lines(&stdout);
    if spoke > 0 {
        return Ok(format!(
            "It printed {} EO does not recognise.",
            lines(spoke)
        ));
    }
    Ok("It printed nothing.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glob(path: &str, pattern: &str) -> bool {
        matches_file_pattern(path.into(), pattern.into()).unwrap()
    }

    #[test]
    fn globs_match_as_typed() {
        assert!(glob("src/a/b.test.ts", "*.test.ts"));
        assert!(glob("src/a/b.ts", "src/**/*.ts"));
        assert!(glob("src/b.ts", "src/**/*.ts"));
        assert!(!glob("src/a/b.ts", "src/*.ts"));
        assert!(glob(".\\src\\x.ts", "./src/x.ts"));
        // `?` is one UTF-16 code unit, so an astral character is two.
        assert!(!glob("😀", "?"));
        assert!(glob("😀", "??"));
        assert!(!glob("a\nb", "**"));
        assert!(!glob("a", ""));
    }

    #[test]
    fn reports_read() {
        let status = "CodeWiki Index Status\r\n  Files: 3\n  Nodes:   10\n  Edges: 7\n";
        assert_eq!(
            read_index_report(status.into()).unwrap(),
            json!({ "files": 3, "nodes": 10, "edges": 7 })
        );
        assert_eq!(read_index_report("Files: 3".into()).unwrap(), Value::Null);
        let sync = "Sync complete: 1 added, 2 modified, 0 removed.";
        assert_eq!(
            read_sync_report(sync.into()).unwrap()["changedFileCount"],
            json!(3)
        );
        assert_eq!(
            read_sync_report("Nothing to sync — ok".into()).unwrap()["added"],
            json!(0)
        );
        assert_eq!(
            read_version(" codewiki 0.2.1\n".into()).unwrap(),
            json!("0.2.1")
        );
        assert_eq!(
            read_version("codewiki 0.3.0-rc.1".into()).unwrap(),
            Value::Null
        );
        assert_eq!(
            read_commit_sha("abcdef1\n".into()).unwrap(),
            json!("abcdef1")
        );
    }

    #[test]
    fn listings_read() {
        let query = "KIND LANGUAGE NAME LOCATION\nfn ts quota /home/some one/a.ts:9\nfooter\n";
        assert_eq!(
            read_symbol_listing(query.into()).unwrap(),
            json!([{ "name": "quota", "path": "/home/some one/a.ts" }])
        );
        let files = "LANGUAGE SIZE NODES PATH\nts 10 2 /r/a b.ts  \n55 file(s) total.";
        assert_eq!(
            read_file_listing(files.into()).unwrap(),
            json!([{ "name": "/r/a b.ts", "path": "/r/a b.ts" }])
        );
        assert_eq!(
            read_symbol_listing("No matches.".into()).unwrap(),
            json!([])
        );
        assert_eq!(read_file_listing("nope".into()).unwrap(), Value::Null);
    }

    #[test]
    fn output_is_explained_not_quoted() {
        let explain = |out: &str, err: &str| explain_output(out.into(), err.into()).unwrap();
        assert_eq!(
            explain("", "Error: NO INDEX FOUND here"),
            "CodeWiki reports there is no index in that directory yet."
        );
        assert_eq!(
            explain("a\n\nb", ""),
            "It printed 2 lines EO does not recognise."
        );
        assert_eq!(
            explain("", " x "),
            "It printed 1 line on stderr that EO does not recognise."
        );
        assert_eq!(explain("", ""), "It printed nothing.");
    }
}
