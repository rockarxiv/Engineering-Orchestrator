//! The regular expressions `runtimes/auth.ts` and `runtimes/signIn.ts` read the CLIs' words with,
//! as JavaScript runs them: each one written out by hand, in the order its engine tries the
//! alternatives and backtracks, with JavaScript's `\s` (`ported::is_js_space`) and its ASCII-only
//! `\w`, `\b` and `/i`. The shell carries no regex engine, and these are few and small; each
//! names the expression it is.

use crate::ported::is_js_space;

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `\b` between `at - 1` and `at`.
fn boundary(text: &[char], at: usize) -> bool {
    let before = at > 0 && word(text[at - 1]);
    let after = at < text.len() && word(text[at]);
    before != after
}

/// Whether `literal` (lower case ASCII) is at `at`, case-insensitively (`/i`).
fn literal_at(text: &[char], at: usize, literal: &str) -> bool {
    (at..).zip(literal.chars()).all(|(index, expected)| {
        text.get(index)
            .is_some_and(|c| c.to_ascii_lowercase() == expected)
    })
}

/// How many characters of JavaScript whitespace start at `at`.
fn spaces(text: &[char], at: usize) -> usize {
    text[at.min(text.len())..]
        .iter()
        .take_while(|c| is_js_space(**c))
        .count()
}

/// `\s+` then `literal`, at `at`: where the literal ends. Greedy whitespace is the only way, since
/// the literal does not start with a space.
fn spaced_literal(text: &[char], at: usize, literal: &str) -> Option<usize> {
    let run = spaces(text, at);
    (run > 0 && literal_at(text, at + run, literal)).then(|| at + run + literal.len())
}

/// `/\u001b\[[0-?]*[ -/]*[@-~]/g`, replaced with nothing: the CSI sequences a decorated line
/// carries.
pub fn strip_ansi(text: &str) -> String {
    let text = chars(text);
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if text[index] == '\u{1b}' && text.get(index + 1) == Some(&'[') {
            let mut end = index + 2;
            while end < text.len() && ('0'..='?').contains(&text[end]) {
                end += 1;
            }
            while end < text.len() && (' '..='/').contains(&text[end]) {
                end += 1;
            }
            if end < text.len() && ('@'..='~').contains(&text[end]) {
                index = end + 1;
                continue;
            }
        }
        out.push(text[index]);
        index += 1;
    }
    out
}

/// `/https?:\/\/[^\s"'<>`]+/g`'s next match at or after `from`: its start and end.
fn next_url(text: &[char], from: usize) -> Option<(usize, usize)> {
    let mut at = from;
    while at + 7 <= text.len() {
        let scheme = if text[at..].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/']) {
            Some(8)
        } else if text[at..].starts_with(&['h', 't', 't', 'p', ':', '/', '/']) {
            Some(7)
        } else {
            None
        };
        if let Some(length) = scheme {
            let body = text[at + length..]
                .iter()
                .take_while(|c| !is_js_space(**c) && !matches!(c, '"' | '\'' | '<' | '>' | '`'))
                .count();
            if body > 0 {
                return Some((at, at + length + body));
            }
        }
        at += 1;
    }
    None
}

/// `/^https?:\/\/(?:localhost|127\.0\.0\.1|\[::1\])(?::\d+)?(?:[/?#]|$)/i`.
fn loopback(url: &[char]) -> bool {
    let after_scheme = if literal_at(url, 0, "https://") {
        8
    } else if literal_at(url, 0, "http://") {
        7
    } else {
        return false;
    };
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        if !literal_at(url, after_scheme, host) {
            continue;
        }
        let mut at = after_scheme + host.len();
        // `(?::\d+)?`, greedy, and then `(?:[/?#]|$)`; backing off the port can only leave a
        // digit or the colon next, which neither alternative takes.
        if url.get(at) == Some(&':') {
            let digits = url[at + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if digits > 0 {
                at += 1 + digits;
            }
        }
        if at == url.len() || matches!(url[at], '/' | '?' | '#') {
            return true;
        }
    }
    false
}

/// `findSignInUrl(transcript, requireTerminator)`: the first URL that is not the CLI's own
/// loopback listener, without its trailing punctuation; while more output may come, only one
/// with something printed after it.
pub fn find_sign_in_url(transcript: &str, require_terminator: bool) -> Option<String> {
    let text = chars(transcript);
    let mut from = 0;
    while let Some((start, end)) = next_url(&text, from) {
        from = end;
        // `.replace(/[.,;:)\]}]+$/, "")`
        let mut kept = end;
        while kept > start && matches!(text[kept - 1], '.' | ',' | ';' | ':' | ')' | ']' | '}') {
            kept -= 1;
        }
        let url = &text[start..kept];
        if loopback(url) {
            continue;
        }
        if require_terminator && end >= text.len() {
            continue;
        }
        return Some(url.iter().collect());
    }
    None
}

/// The labelled form's capture after one `code`, as the engine backtracks through
/// `(?:\s+is)?\s*[:=]?\s*["'`]?([A-Za-z0-9][A-Za-z0-9-]{3,})`.
fn labelled_tail(text: &[char], at: usize) -> Option<String> {
    for with_is in [true, false] {
        let start = if with_is {
            match spaced_literal(text, at, "is") {
                Some(end) => end,
                None => continue,
            }
        } else {
            at
        };
        let first = spaces(text, start);
        for skipped in (0..=first).rev() {
            let after_space = start + skipped;
            for colon in [true, false] {
                let after_colon = if colon {
                    if !matches!(text.get(after_space), Some(':' | '=')) {
                        continue;
                    }
                    after_space + 1
                } else {
                    after_space
                };
                let second = spaces(text, after_colon);
                for skipped in (0..=second).rev() {
                    let after_second = after_colon + skipped;
                    for quote in [true, false] {
                        let group = if quote {
                            if !matches!(text.get(after_second), Some('"' | '\'' | '`')) {
                                continue;
                            }
                            after_second + 1
                        } else {
                            after_second
                        };
                        if !text.get(group).is_some_and(char::is_ascii_alphanumeric) {
                            continue;
                        }
                        let rest = text[group + 1..]
                            .iter()
                            .take_while(|c| c.is_ascii_alphanumeric() || **c == '-')
                            .count();
                        if rest >= 3 {
                            return Some(text[group..group + 1 + rest].iter().collect());
                        }
                    }
                }
            }
        }
    }
    None
}

/// `codeShaped`: upper case, and a digit or a dash in it.
fn code_shaped(value: &str) -> bool {
    let mut characters = value.chars();
    let first = characters.next();
    first.is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && value.chars().count() >= 4
        && value
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
        && value.chars().any(|c| c.is_ascii_digit() || c == '-')
}

/// `findVerificationCode(transcript)`: the labelled form first, then a dashed run of capitals and
/// digits outside any URL.
pub fn find_verification_code(transcript: &str) -> Option<String> {
    let text = chars(transcript);
    // `(?:one[- ]time|user|device|verification)?\s*code…`: the prefix and the spaces before
    // `code` change where a match starts, never what it captures, so the first `code` whose tail
    // matches is the one the leftmost match captures.
    let labelled = (0..text.len())
        .filter(|at| literal_at(&text, *at, "code"))
        .find_map(|at| labelled_tail(&text, at + 4));
    if let Some(code) = labelled
        && code_shaped(&code)
    {
        return Some(code);
    }

    // `transcript.replace(/https?:\/\/\S+/g, " ")`
    let mut plain = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let scheme = if literal_exact(&text, at, "https://") {
            8
        } else if literal_exact(&text, at, "http://") {
            7
        } else {
            0
        };
        if scheme > 0 {
            let body = text[at + scheme..]
                .iter()
                .take_while(|c| !is_js_space(**c))
                .count();
            if body > 0 {
                plain.push(' ');
                at += scheme + body;
                continue;
            }
        }
        plain.push(text[at]);
        at += 1;
    }

    // `/\b([A-Z0-9]{4,8}-[A-Z0-9]{4,8})\b/`
    let shaped = |c: &char| c.is_ascii_uppercase() || c.is_ascii_digit();
    for start in 0..plain.len() {
        if !boundary(&plain, start) {
            continue;
        }
        for first in (4..=8).rev() {
            if start + first >= plain.len()
                || !plain[start..start + first].iter().all(shaped)
                || plain[start + first] != '-'
            {
                continue;
            }
            let second_start = start + first + 1;
            for second in (4..=8).rev() {
                let end = second_start + second;
                if end > plain.len() || !plain[second_start..end].iter().all(shaped) {
                    continue;
                }
                if boundary(&plain, end) {
                    return Some(plain[start..end].iter().collect());
                }
            }
        }
    }
    None
}

/// `literal` at `at`, case-sensitively.
fn literal_exact(text: &[char], at: usize, literal: &str) -> bool {
    (at..)
        .zip(literal.chars())
        .all(|(index, expected)| text.get(index) == Some(&expected))
}

/// `/not\s+(?:logged|signed)\s+in|logged\s+out|no\s+credentials|run\s+["'`]?codex\s+login/i`.
pub fn codex_signed_out(said: &str) -> bool {
    let text = chars(said);
    (0..text.len()).any(|at| {
        let not = literal_at(&text, at, "not")
            && ["logged", "signed"].iter().any(|verb| {
                spaced_literal(&text, at + 3, verb)
                    .and_then(|end| spaced_literal(&text, end, "in"))
                    .is_some()
            });
        let out = literal_at(&text, at, "logged") && spaced_literal(&text, at + 6, "out").is_some();
        let credentials =
            literal_at(&text, at, "no") && spaced_literal(&text, at + 2, "credentials").is_some();
        let login = literal_at(&text, at, "run") && {
            let run = spaces(&text, at + 3);
            run > 0 && {
                let mut next = at + 3 + run;
                // `["'`]?`, greedy; backing off leaves the quote, which `codex` is not.
                if matches!(text.get(next), Some('"' | '\'' | '`')) {
                    next += 1;
                }
                literal_at(&text, next, "codex")
                    && spaced_literal(&text, next + 5, "login").is_some()
            }
        };
        not || out || credentials || login
    })
}

/// `/^\s*api\s+key\s+configured\b/im`.
pub fn codex_api_key_configured(said: &str) -> bool {
    let text = chars(said);
    let line_starts = std::iter::once(0).chain(
        text.iter()
            .enumerate()
            .filter(|(_, c)| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .map(|(at, _)| at + 1),
    );
    for start in line_starts {
        let at = start + spaces(&text, start);
        if !literal_at(&text, at, "api") {
            continue;
        }
        let Some(end) = spaced_literal(&text, at + 3, "key")
            .and_then(|end| spaced_literal(&text, end, "configured"))
        else {
            continue;
        };
        if boundary(&text, end) {
            return true;
        }
    }
    false
}

/// `/(?:logged|signed)\s+in(?:\s+(?:using|with|as)\s+(?<method>[^\n]+))?/i`'s first match: whether
/// there is one, and its `method` when the optional group matched.
pub fn codex_signed_in(said: &str) -> Option<Option<String>> {
    let text = chars(said);
    let end = (0..text.len()).find_map(|at| {
        ["logged", "signed"]
            .iter()
            .filter(|verb| literal_at(&text, at, verb))
            .find_map(|verb| spaced_literal(&text, at + verb.len(), "in"))
    })?;
    let method = (|| {
        let run = spaces(&text, end);
        if run == 0 {
            return None;
        }
        let keyword = ["using", "with", "as"]
            .iter()
            .find(|keyword| literal_at(&text, end + run, keyword))?;
        let after = end + run + keyword.len();
        let space = spaces(&text, after);
        for taken in (1..=space).rev() {
            let from = after + taken;
            let rest = text[from..].iter().take_while(|c| **c != '\n').count();
            if rest > 0 {
                return Some(text[from..from + rest].iter().collect::<String>());
            }
        }
        None
    })();
    Some(method)
}

/// `/[\w.+-]+@[\w-]+\.[\w.-]+/`'s first match.
pub fn email(said: &str) -> Option<String> {
    let text = chars(said);
    let local = |c: &char| word(*c) || matches!(c, '.' | '+' | '-');
    let host = |c: &char| word(*c) || *c == '-';
    let tail = |c: &char| word(*c) || matches!(c, '.' | '-');
    for start in 0..text.len() {
        let name = text[start..].iter().take_while(|c| local(c)).count();
        if name == 0 || text.get(start + name) != Some(&'@') {
            continue;
        }
        let domain_start = start + name + 1;
        let domain = text[domain_start..].iter().take_while(|c| host(c)).count();
        if domain == 0 || text.get(domain_start + domain) != Some(&'.') {
            continue;
        }
        let rest_start = domain_start + domain + 1;
        let rest = text[rest_start..].iter().take_while(|c| tail(c)).count();
        if rest == 0 {
            continue;
        }
        return Some(text[start..rest_start + rest].iter().collect());
    }
    None
}

/// `/api[\s_-]?key|apikey|console|bedrock|vertex/i`.
pub fn api_key_method(text: &str) -> bool {
    let text = chars(text);
    (0..text.len()).any(|at| {
        (literal_at(&text, at, "api")
            && (literal_at(&text, at + 3, "key")
                || (text
                    .get(at + 3)
                    .is_some_and(|c| is_js_space(*c) || matches!(c, '_' | '-'))
                    && literal_at(&text, at + 4, "key"))))
            || ["apikey", "console", "bedrock", "vertex"]
                .iter()
                .any(|literal| literal_at(&text, at, literal))
    })
}

/// `/claude\.?ai|chatgpt|subscription|\bpro\b|\bmax\b|\bplus\b|\bteam\b|\benterprise\b/i`.
pub fn subscription_method(text: &str) -> bool {
    let text = chars(text);
    (0..text.len()).any(|at| {
        (literal_at(&text, at, "claude")
            && (literal_at(&text, at + 6, "ai")
                || (text.get(at + 6) == Some(&'.') && literal_at(&text, at + 7, "ai"))))
            || ["chatgpt", "subscription"]
                .iter()
                .any(|literal| literal_at(&text, at, literal))
            || ["pro", "max", "plus", "team", "enterprise"]
                .iter()
                .any(|literal| {
                    boundary(&text, at)
                        && literal_at(&text, at, literal)
                        && boundary(&text, at + literal.len())
                })
    })
}

/// `/[(),.\s]+$/` and then `/^[(,.\s]+/`, each replaced with nothing.
pub fn trim_method(method: &str) -> String {
    let trailing = |c: char| matches!(c, '(' | ')' | ',' | '.') || is_js_space(c);
    let leading = |c: char| matches!(c, '(' | ',' | '.') || is_js_space(c);
    method
        .trim_end_matches(trailing)
        .trim_start_matches(leading)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_skip_the_loopback_listener_and_half_printed_ones() {
        let codex = "Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://auth.openai.com/oauth/authorize?a=1&b=2\n";
        assert_eq!(
            find_sign_in_url(codex, true).as_deref(),
            Some("https://auth.openai.com/oauth/authorize?a=1&b=2")
        );
        assert_eq!(find_sign_in_url("visit https://x.example/a", true), None);
        assert_eq!(
            find_sign_in_url("visit https://x.example/a", false).as_deref(),
            Some("https://x.example/a")
        );
        assert_eq!(
            find_sign_in_url("(see https://x.example/a).)\n", true).as_deref(),
            Some("https://x.example/a")
        );
        assert_eq!(find_sign_in_url("http://127.0.0.1:99/x ", true), None);
        assert_eq!(find_sign_in_url("HTTPS://LOCALHOST ", false), None);
        assert_eq!(
            find_sign_in_url("http://localhostx.com ", true).as_deref(),
            Some("http://localhostx.com")
        );
    }

    #[test]
    fn verification_codes_are_labelled_or_shaped() {
        assert_eq!(
            find_verification_code("Enter this one-time code: ABCD-1234\n").as_deref(),
            Some("ABCD-1234")
        );
        assert_eq!(
            find_verification_code("Your code is \"WXYZ-9876\"").as_deref(),
            Some("WXYZ-9876")
        );
        assert_eq!(find_verification_code("No code here"), None);
        assert_eq!(
            find_verification_code("go to https://x/ABCD-1234 then type QWER-5678 now").as_deref(),
            Some("QWER-5678")
        );
        assert_eq!(
            find_verification_code("codex code island ABCD-EFGH").as_deref(),
            Some("ABCD-EFGH")
        );
    }

    #[test]
    fn codex_s_sentences() {
        assert!(codex_signed_out("Not logged in"));
        assert!(codex_signed_out("please Run `codex   login`"));
        assert!(!codex_signed_out("Logged in using ChatGPT"));
        assert_eq!(
            codex_signed_in("Logged in using ChatGPT"),
            Some(Some("ChatGPT".to_owned()))
        );
        assert_eq!(codex_signed_in("Signed in"), Some(None));
        assert_eq!(codex_signed_in("nope"), None);
        assert_eq!(
            codex_signed_in("Logged in using   "),
            Some(Some(" ".to_owned()))
        );
        assert!(codex_api_key_configured(
            "x\n  API key configured - sk-…\nmore"
        ));
        assert!(!codex_api_key_configured("an API key configured"));
        assert_eq!(
            email("Logged in as a.b+c@d-e.co.uk.").as_deref(),
            Some("a.b+c@d-e.co.uk.")
        );
        assert_eq!(trim_method(" (x@y.z), "), "x@y.z");
    }

    #[test]
    fn kinds_of_method() {
        assert!(api_key_method("an API key"));
        assert!(api_key_method("console"));
        assert!(api_key_method("api_key"));
        assert!(!api_key_method("apiXkey"));
        assert!(subscription_method("claude.ai"));
        assert!(subscription_method("ClaudeAI"));
        assert!(subscription_method("max"));
        assert!(!subscription_method("maximum"));
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(strip_ansi("\u{1b}[1;32mhi\u{1b}[0m"), "hi");
        assert_eq!(strip_ansi("\u{1b}[1;32"), "\u{1b}[1;32");
    }
}
