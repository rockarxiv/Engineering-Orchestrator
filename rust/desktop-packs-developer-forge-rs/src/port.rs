//! The Rust port of the pure half of `apps/desktop/src/main/packs/developer/forge/`: what a
//! pull request says (`body.ts`), how a forge's state word reads (`mergeState.ts`), and which
//! forge a remote is on (`remote.ts`). Everything that runs a CLI or git stays in TypeScript.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). The patterns are JS
//! regexes without the `u` flag: `\s` is JS's own set (`is_js_whitespace`), `.` stops at every JS line
//! terminator, and `/i` folds as JS's non-unicode `Canonicalize` does (`canonical`).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt, is_js_whitespace};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

/// What JS `.` does not match.
const JS_LINE_END: &str = r"\n\r\x{2028}\x{2029}";

// recorded-literal: the constant MAX_BODY_CHARS from body.ts
const MAX_BODY_CHARS: usize = 20_000;

type Pattern = LazyLock<Result<Regex, regex::Error>>;

/// `/^(?:([^@/]+)@)?([^/:]+):(?!\/)(.+)$/`: the lookahead folded into the first `.`.
static SCP: Pattern = LazyLock::new(|| {
    Regex::new(&format!(
        "^(?:([^@/]+)@)?([^/:]+):([^/{JS_LINE_END}][^{JS_LINE_END}]*)$"
    ))
});

fn pattern(p: &'static Pattern) -> Result<&'static Regex, String> {
    p.as_ref().map_err(|e| format!("SyntaxError: {e}"))
}

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// JS `Canonicalize` for a non-unicode `/i` regex: the simple uppercase when it is one code
/// unit, except that nothing outside ASCII folds into it.
fn canonical(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) if c.len_utf16() == 1 && u.len_utf16() == 1 => {
                    if (c as u32) >= 128 && (u as u32) < 128 {
                        c
                    } else {
                        u
                    }
                }
                _ => c,
            }
        })
        .collect()
}

/// `value.trim()` on an optional field: `undefined` for nullish, a throw for a non-string.
fn trimmed_field(input: &Js<'_>, key: &str) -> Result<Option<String>, String> {
    let value = input.get(key)?;
    if value.is_nullish() {
        return Ok(None);
    }
    match value.as_string() {
        Some(s) => Ok(Some(trim(&s).to_owned())),
        None => Err(format!("TypeError: input.{key}?.trim is not a function")),
    }
}

/// The template literal `${value}`.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// Port of `buildPullRequestTitle` (`apps/desktop/src/main/packs/developer/forge/body.ts:73`).
pub fn build_pull_request_title(facts: Value) -> Result<String, String> {
    let facts = Js::of(&facts);
    let mut name = facts.get("reference")?;
    if name.is_nullish() {
        name = facts.get("jiraKey")?;
    }
    if name.is_nullish() {
        name = facts.get("itemKey")?;
    }
    let title = facts.get("itemTitle")?;
    let Some(name) = name.as_string() else {
        return Err(if name.is_nullish() {
            format!(
                "TypeError: Cannot read properties of {} (reading 'replace')",
                tpl(&name)
            )
        } else {
            "TypeError: name.replace is not a function".to_owned()
        });
    };
    let rest = without_leading_name(&title, &name)?;
    Ok(if rest.is_empty() {
        name
    } else {
        format!("{name}: {rest}")
    })
}

/// `withoutLeadingName`: `^\s*NAME(?:\s*[-:\u2013\u2014]\s*|\s+|$)`, case-insensitive,
/// matched by hand as the backtracking engine would: the leading `\s*` gives back one
/// space at a time, and the alternatives are tried in order.
fn without_leading_name(title: &Js<'_>, name: &str) -> Result<String, String> {
    let text = tpl(title);
    let (folded, name) = (canonical(&text), canonical(name));
    let leading = folded.len() - folded.trim_start_matches(is_js_whitespace).len();
    let found = (0..=leading)
        .rev()
        .filter(|at| folded.is_char_boundary(*at))
        .find_map(|at| {
            separator_end(folded[at..].strip_prefix(name.as_str())?).map(|n| folded.len() - n)
        });
    let Some(end) = found else {
        return Ok(text);
    };
    let Some(title) = title.as_string() else {
        return Err("TypeError: title.slice is not a function".to_owned());
    };
    // `canonical` maps char to char, so the match's length in chars is the title's.
    let chars = folded[..end].chars().count();
    let rest: String = title.chars().skip(chars).collect();
    Ok(trim(&rest).to_owned())
}

/// `SEPARATOR` at the start of `rest`: how much of `rest` is left after it, when it matches.
fn separator_end(rest: &str) -> Option<usize> {
    let spaced = rest.trim_start_matches(is_js_whitespace);
    if let Some(after) = spaced.strip_prefix(['-', ':', '\u{2013}', '\u{2014}']) {
        return Some(after.trim_start_matches(is_js_whitespace).len());
    }
    (spaced.len() < rest.len() || rest.is_empty()).then_some(spaced.len())
}

/// Port of `buildPullRequestBody` (`apps/desktop/src/main/packs/developer/forge/body.ts:89`).
pub fn build_pull_request_body(input: Value) -> Result<Value, String> {
    let input = Js::of(&input);
    let (prose, fallback) = chose_prose(&input)?;
    let body = format!(
        "{}\n\n---\n\n{}",
        trim(&prose),
        facts_block(&input.get("facts")?)?
    );
    let units: Vec<u16> = body.encode_utf16().collect();
    let text = if units.len() > MAX_BODY_CHARS {
        let mut cut = units[..MAX_BODY_CHARS].to_vec();
        cut.extend("\n\n_(truncated by EO)_".encode_utf16());
        crate::js::utf16_string(&cut)
    } else {
        Value::String(body)
    };
    Ok(json!({ "text": text, "fallback": fallback }))
}

/// `choseProse`: the prose, in order of how much anyone should trust it.
fn chose_prose(input: &Js<'_>) -> Result<(String, bool), String> {
    if let Some(agent) = trimmed_field(input, "agentBody")?.filter(|s| !s.is_empty()) {
        return Ok((agent, false));
    }
    for key in ["template", "implementSummary", "itemBody"] {
        if let Some(prose) = trimmed_field(input, key)?.filter(|s| !s.is_empty()) {
            return Ok((prose, true));
        }
    }
    Ok((
        "_No description was written for this change._".to_owned(),
        true,
    ))
}

/// `list.length > 0`, then the list's elements for `.map`.
fn listed(facts: &Js<'_>, key: &str) -> Result<Option<Vec<Value>>, String> {
    let list = facts.get(key)?;
    if !gt(&list.get("length")?, &Js::owned(json!(0))) {
        return Ok(None);
    }
    match list.kind() {
        Kind::Array(items) => Ok(Some(items.to_vec())),
        _ => Err(format!("TypeError: facts.{key}.map is not a function")),
    }
}

/// `factsBlock`: the block EO signs its name to.
fn facts_block(facts: &Js<'_>) -> Result<String, String> {
    let reference = facts.get("reference")?;
    let mut lines = vec!["<!-- eo:facts -->".to_owned()];
    lines.push(if reference.is_null() {
        format!(
            "**{}** · `{}` → `{}`",
            tpl(&facts.get("itemKey")?),
            tpl(&facts.get("branch")?),
            tpl(&facts.get("baseBranch")?)
        )
    } else {
        format!("**{}**", tpl(&reference))
    });

    if let Some(criteria) = listed(facts, "acceptanceCriteria")? {
        lines.extend(["".to_owned(), "**Acceptance criteria**".to_owned()]);
        lines.extend(criteria.iter().map(|c| format!("- {}", tpl(&Js::of(c)))));
    }

    if let Some(checks) = listed(facts, "checks")? {
        let rendered = checks
            .iter()
            .map(|check| {
                let check = Js::of(check);
                let name = tpl(&check.get("name")?);
                let mark = if check.get("notChecked")?.strict_eq(&Js::owned(json!(true))) {
                    "not checked"
                } else if check.get("passed")?.truthy() {
                    "✓"
                } else {
                    "✗"
                };
                Ok(format!("{name} {mark}"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        lines.extend([
            String::new(),
            format!("**Checks** — {}", rendered.join(" · ")),
        ]);
    }

    let jira_key = facts.get("jiraKey")?;
    if jira_key.truthy() && facts.get("reference")?.is_null() {
        let url = facts.get("jiraUrl")?;
        let linked = if url.truthy() {
            format!("[{}]({})", tpl(&jira_key), tpl(&url))
        } else {
            tpl(&jira_key)
        };
        lines.extend([String::new(), format!("**Jira** — {linked}")]);
    }

    lines.extend([String::new(), "Opened by EO.".to_owned()]);
    Ok(lines.join("\n"))
}

/// Port of `normaliseForgeState` (`apps/desktop/src/main/packs/developer/forge/mergeState.ts:107`).
pub fn normalise_forge_state(raw: String) -> Result<Value, String> {
    Ok(json!(match raw.to_lowercase().as_str() {
        "merged" => Some("merged"),
        "open" | "opened" => Some("open"),
        "closed" => Some("closed"),
        _ => None,
    }))
}

/// Port of `parseRemoteUrl` (`apps/desktop/src/main/packs/developer/forge/remote.ts:31`).
pub fn parse_remote_url(url: String) -> Result<Value, String> {
    Ok(parse_remote(&url)?.unwrap_or(Value::Null))
}

fn parse_remote(url: &str) -> Result<Option<Value>, String> {
    let trimmed = trim(url);
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(scp) = pattern(&SCP)?.captures(trimmed)
        && !trimmed.contains("://")
    {
        let host = scp.get(2).map_or("", |m| m.as_str());
        let path = scp.get(3).map_or("", |m| m.as_str());
        return Ok(normalise(host, path));
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return Ok(None);
    };
    let hostname = parsed.host_str().unwrap_or("");
    if hostname.is_empty() {
        return Ok(None);
    }
    Ok(normalise(hostname, parsed.path()))
}

fn normalise(host: &str, raw_path: &str) -> Option<Value> {
    let path = raw_path.trim_start_matches('/').trim_end_matches('/');
    let path = match path.len().checked_sub(4) {
        Some(at) if path.is_char_boundary(at) && path[at..].eq_ignore_ascii_case(".git") => {
            &path[..at]
        }
        _ => path,
    };
    if path.is_empty() || !path.contains('/') {
        return None;
    }
    Some(json!({ "host": host.to_lowercase(), "path": path }))
}

/// Port of `guessForge` (`apps/desktop/src/main/packs/developer/forge/remote.ts:71`).
pub fn guess_forge(host: String) -> Result<Value, String> {
    let lower = host.to_lowercase();
    Ok(json!(match lower.as_str() {
        "github.com" | "www.github.com" => Some("github"),
        "gitlab.com" | "www.gitlab.com" => Some("gitlab"),
        _ => None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Value {
        json!({
            "itemKey": "EO-1", "itemTitle": "eo-1 — Fix it", "branch": "eo/EO-1", "baseBranch": "main",
            "acceptanceCriteria": ["works"], "checks": [{ "name": "test", "passed": true }],
            "jiraKey": null, "jiraUrl": null, "reference": null,
        })
    }

    #[test]
    fn title_names_the_work_once() {
        assert_eq!(build_pull_request_title(facts()).unwrap(), "EO-1: Fix it");
        let mut bare = facts();
        bare["itemTitle"] = json!("EO-1");
        assert_eq!(build_pull_request_title(bare).unwrap(), "EO-1");
        let mut other = facts();
        other["itemTitle"] = json!("EO-12 later");
        assert_eq!(
            build_pull_request_title(other).unwrap(),
            "EO-1: EO-12 later"
        );
        assert!(build_pull_request_title(Value::Null).is_err());
        let mut spaced = facts();
        spaced["reference"] = json!(" R");
        spaced["itemTitle"] = json!("  r:  rest ");
        assert_eq!(build_pull_request_title(spaced).unwrap(), " R: rest");
        let mut glued = facts();
        glued["itemTitle"] = json!("EO-1x");
        assert_eq!(build_pull_request_title(glued).unwrap(), "EO-1: EO-1x");
    }

    #[test]
    fn folding_is_javascripts() {
        assert_eq!(canonical("é k \u{212A} ß"), "É K \u{212A} ß");
        assert_eq!(canonical("ı"), "ı");
    }

    #[test]
    fn body_falls_back_and_signs() {
        let out = build_pull_request_body(json!({ "facts": facts() })).unwrap();
        assert_eq!(out["fallback"], json!(true));
        let text = out["text"].as_str().unwrap();
        assert!(text.starts_with("_No description"));
        assert!(text.contains("**Checks** — test ✓"));
        assert!(build_pull_request_body(json!({ "agentBody": 3, "facts": facts() })).is_err());
    }

    #[test]
    fn remotes_parse() {
        let scp = parse_remote_url("git@github.com:owner/repo.git".into()).unwrap();
        assert_eq!(scp, (json!({ "host": "github.com", "path": "owner/repo" })));
        let ssh = parse_remote_url("ssh://git@GitLab.example.com:2222/g/s/r.git".into()).unwrap();
        assert_eq!(
            ssh,
            (json!({ "host": "gitlab.example.com", "path": "g/s/r" }))
        );
        assert_eq!(
            parse_remote_url("https://github.com/owner".into()).unwrap(),
            Value::Null
        );
        assert_eq!(
            guess_forge("WWW.GitHub.com".into()).unwrap(),
            json!("github")
        );
        assert_eq!(
            normalise_forge_state("OPENED".into()).unwrap(),
            json!("open")
        );
    }
}
