//! The Rust port of `packages/core/src/mentions.ts`: pure text parsing of `@mentions` and
//! rerun requests. Resolving a token to an agent or a person needs the database and stays in
//! the desktop app.
//!
//! The patterns are JS regexes without the `u` flag, so their classes and `\b` are ASCII;
//! here they are spelled as explicit ASCII classes and `(?-u:\b)`. JS `\s` is its own
//! Unicode set (with U+FEFF, without U+0085), spelled out as `JS_SPACE`. `toLowerCase` is
//! Rust's `to_lowercase`, which keeps V8's Final_Sigma rule and full mappings (`İ`, `K`).

#![forbid(unsafe_code)]

use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

/// JS `\s`: WhiteSpace and LineTerminator.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

type Pattern = LazyLock<Result<Regex, regex::Error>>;

/// `/@([a-zA-Z0-9_-]+)/g`
static MENTION_PATTERN: Pattern = LazyLock::new(|| Regex::new("@([a-zA-Z0-9_-]+)"));
/// `/\bre[\s-]+run\b/g`
static RE_RUN: Pattern =
    LazyLock::new(|| Regex::new(&format!(r"(?-u:\b)re[{JS_SPACE}-]+run(?-u:\b)")));
/// `/[^a-z0-9]+/g`
static NOT_WORD: Pattern = LazyLock::new(|| Regex::new("[^a-z0-9]+"));

fn pattern(p: &'static Pattern) -> Result<&'static Regex, String> {
    p.as_ref().map_err(|e| format!("SyntaxError: {e}"))
}

/// Port of `extractMentionTokens` (`packages/core/src/mentions.ts:7`): every `@token` in a
/// comment body, in order, duplicates included.
pub fn extract_mention_tokens(body: String) -> Result<Vec<String>, String> {
    Ok(pattern(&MENTION_PATTERN)?
        .captures_iter(&body)
        .filter_map(|m| m.get(1).map(|g| g.as_str().to_owned()))
        .collect())
}

fn normalize(token: &str) -> String {
    token
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// Port of `normalizeMentionToken` (`packages/core/src/mentions.ts:12`).
pub fn normalize_mention_token(token: String) -> Result<String, String> {
    Ok(normalize(&token))
}

/// Port of `mentionMatches` (`packages/core/src/mentions.ts:33`): the empty normalization
/// identifies no one, so it matches no one.
pub fn mention_matches(normalized_token: String, name_or_role: String) -> Result<bool, String> {
    Ok(!normalized_token.is_empty() && normalize(&name_or_role) == normalized_token)
}

/// Words that carry no request of their own (EO-135).
#[rustfmt::skip]
const RERUN_FILLER: [&str; 28] = [
    "a", "and", "can", "could", "hello", "hey", "hi", "it", "just", "kindly",
    "now", "ok", "okay", "one", "please", "pls", "plz", "step", "thanks", "thank",
    "that", "the", "then", "this", "u", "will", "would", "you",
];

/// The requests EO reads as "run this step again", once filler is gone.
#[rustfmt::skip]
const RERUN_REQUESTS: [&str; 9] = [
    "again", "go again", "redo", "rerun", "restart", "retry", "run again", "start over", "try again",
];

/// Port of `asksToRerun` (`packages/core/src/mentions.ts:91`). Mentions are stripped first,
/// so the agent's name never counts as content.
pub fn asks_to_rerun(body: String) -> Result<bool, String> {
    let filler: HashSet<&str> = RERUN_FILLER.into_iter().collect();
    let stripped = pattern(&MENTION_PATTERN)?.replace_all(&body, " ");
    let lowered = stripped.to_lowercase();
    // "re-run" and "re run" are the same word typed two other ways.
    let joined = pattern(&RE_RUN)?.replace_all(&lowered, "rerun");
    let spaced = pattern(&NOT_WORD)?.replace_all(&joined, " ");
    let content = spaced
        .split(' ')
        .filter(|word| !word.is_empty() && !filler.contains(word))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(RERUN_REQUESTS.contains(&content.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_ascii_tokens_only() {
        let got = extract_mention_tokens("@a-b, @é @c_d@e".into());
        assert_eq!(
            got,
            Ok(vec!["a-b".to_owned(), "c_d".to_owned(), "e".to_owned()])
        );
    }

    #[test]
    fn normalizes_with_full_lowercase() {
        assert_eq!(normalize("İ\u{212A}-X"), "ikx");
        assert_eq!(mention_matches(String::new(), "•••".into()), Ok(false));
    }

    #[test]
    fn reads_rerun_requests() {
        assert_eq!(asks_to_rerun("@bot please re-run".into()), Ok(true));
        assert_eq!(asks_to_rerun("re\u{FEFF}run".into()), Ok(true));
        assert_eq!(asks_to_rerun("re\u{85}run".into()), Ok(false));
        assert_eq!(asks_to_rerun("ére run".into()), Ok(true));
        assert_eq!(asks_to_rerun("@rerun-bot hello".into()), Ok(false));
    }
}
