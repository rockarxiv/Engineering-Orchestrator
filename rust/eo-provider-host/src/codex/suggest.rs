//! The suggested next message (`providers/promptSuggestion.ts`, and the rules in `codex.ts` that
//! decide whether one is asked for at all): EO's prompt, the filters an answer is held to, and
//! the outcomes the supervisor records (EO-808, EO-810, EO-894).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

pub const PROMPT: &str = r#"[EO: suggest the person's next message]

This is not a message from the person, and nothing you write here is shown to them as yours. Do not call any tool: every call on this turn is refused.

Read the conversation so far and predict the very next message the person would type into this chat themselves. Not what you think they ought to do next: what they would most likely send.

- When your last answer offered choices, give the one the person would most likely pick.
- When your last answer asked whether to go on, answer as they would: "yes" or "go ahead".
- When your last answer reported an error, or you and the person misunderstood each other, give nothing.
- When the next step is not obvious, or the subject is sensitive (credentials, a security incident, somebody's private data), give nothing.

Write it the way the person writes, in 2 to 12 words and one sentence at most. Never thank or praise, never ask a question, never speak as the assistant ("Let me…", "I'll…"), and never bring up anything the person has not raised.

Answers that fit: "file it on Delivery", "publish the draft", "approve the proposal", "run the tests", "yes".

Return only JSON matching this schema, with nothing before or after it:

{ "suggestion": string | null }

Put the message in "suggestion" as the person would type it: no quotes around it, no label, no explanation. When there is nothing to suggest, "suggestion" is null."#;

pub const MAX_UNCACHED_TOKENS: f64 = 10_000.0;
pub const MIN_COMPLETED_TURNS: u64 = 2;
pub const TIMEOUT_MS: u64 = 30_000;
pub const NEAR_LIMIT_PERCENT: f64 = 90.0;
/// `SUGGESTION_THREAD_SOURCE`.
pub const THREAD_SOURCE: &str = "prompt_suggestion";

const ONE_WORD_ANSWERS: &[&str] = &[
    "yes", "yeah", "yep", "sure", "ok", "okay", "continue", "push", "commit", "deploy", "stop",
    "no",
];

fn pattern(source: &str) -> Regex {
    Regex::new(source).unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
}

/// JavaScript's `\b`: between an ASCII word character and anything else.
const B: &str = r"(?-u:\b)";
/// JavaScript's `\w`.
const W: &str = "[A-Za-z0-9_]";

static META_REPLIES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        pattern("(?i)nothing to suggest"),
        pattern("(?i)no suggestion"),
        pattern(&format!("(?i)^(stay(ing)? )?silen(ce|t){B}")),
        pattern(&format!("(?i)^none{B}")),
        pattern(&format!("(?i)^nothing{B}")),
        pattern(&format!("(?i)^n/a{B}")),
    ]
});
static API_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        "(?i)^(api error|error{B}|an error occurred|request (failed|timed out)|internal server error)"
    ))
});
static PRAISE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        "(?i){B}(thanks|thank you|thx|looks good|lgtm|perfect|great|awesome|excellent|amazing|brilliant|well done|good job|nice work|nice job|love it){B}"
    ))
});
static AGENT_VOICE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        "(?i)^(?:(?:let me|i'll|i will|i've|i have|i'm|i am|i can|i would|i think|i notice|here's|here is|here are|that's|this is|this will|you can|you should|you could|you might|of course|certainly|absolutely){B}|sure,)"
    ))
});
static LEADING_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)^(suggested (reply|message|next message)|suggestion|next message|reply|prediction)\s*:\s*",
    )
});
static LABEL: LazyLock<Regex> = LazyLock::new(|| pattern(&format!("^{W}+: ")));
static SENTENCES: LazyLock<Regex> = LazyLock::new(|| pattern(r"[.!?]\s+\S"));

/// `/^<([A-Za-z][\w-]*)[^>]*>([\s\S]*)<\/\1\s*>$/`: what is inside one tag wrapping the whole
/// answer, by hand, for its back-reference.
fn wrapping_tag(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('<')?;
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let run = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    // `[^>]*>`: the opening tag ends at the first `>`.
    let body_start = 1 + rest.find('>')? + 1;
    // `<\/\1\s*>$`: the answer ends with the closing tag. The name is as long as it can be and
    // still match, as backtracking finds.
    let closing = text
        .strip_suffix('>')?
        .trim_end_matches(crate::text::is_js_space);
    for len in (1..=run).rev() {
        let tag = format!("</{}", &rest[..len]);
        if let Some(body) = closing.strip_suffix(tag.as_str())
            && body.len() >= body_start
        {
            return Some(&text[body_start..body.len()]);
        }
    }
    None
}

/// `droppedBy`.
fn dropped_by(text: &str) -> Option<&'static str> {
    if text.is_empty() {
        return Some("empty");
    }
    let lower = text.to_lowercase();
    let bare = lower.trim_end_matches(['.', '!']);
    if bare == "done" {
        return Some("done");
    }
    if META_REPLIES.iter().any(|r| r.is_match(text)) {
        return Some("meta_reply");
    }
    let first = text.chars().next();
    let last = text.chars().last();
    if crate::text::js_len(text) >= 2
        && matches!(first, Some('(' | '[' | '{'))
        && matches!(last, Some(')' | ']' | '}'))
    {
        return Some("bracketed");
    }
    if API_ERROR.is_match(text) {
        return Some("api_error");
    }
    if LABEL.is_match(text) {
        return Some("label");
    }
    if text.contains(['\n', '\r', '*']) {
        return Some("formatting");
    }
    if crate::text::js_len(text) >= 100 {
        return Some("too_long");
    }
    let words = text
        .split(crate::text::is_js_space)
        .filter(|w| !w.is_empty())
        .count();
    if words < 2 && !text.starts_with('/') && !ONE_WORD_ANSWERS.contains(&bare) {
        return Some("too_few_words");
    }
    if words > 12 {
        return Some("too_many_words");
    }
    if SENTENCES.is_match(text) {
        return Some("multiple_sentences");
    }
    if PRAISE.is_match(text) {
        return Some("praise");
    }
    if AGENT_VOICE.is_match(text) {
        return Some("agent_voice");
    }
    None
}

/// `judgeSuggestion`.
fn judge(answer: &str) -> Result<String, &'static str> {
    let mut text = crate::text::js_trim(answer).to_string();
    if let Some(inside) = wrapping_tag(&text) {
        text = crate::text::js_trim(inside).to_string();
    }
    let text = crate::text::js_trim(&LEADING_LABEL.replace(&text, "")).to_string();
    match dropped_by(&text) {
        None => Ok(text),
        Some(rule) => Err(rule),
    }
}

/// `SuggestionAnswerSchema.safeParse(JSON.parse(answer))`: `{ suggestion: string | null }`.
fn answer_of(answer: &str) -> Option<Option<String>> {
    let parsed: Value = serde_json::from_str(answer).ok()?;
    let Value::Object(object) = parsed else {
        return None;
    };
    match object.get("suggestion")? {
        Value::Null => Some(None),
        Value::String(s) => Some(Some(s.clone())),
        _ => None,
    }
}

/// `isSuggestionAnswer`.
pub fn is_suggestion_answer(answer: &str) -> bool {
    answer_of(answer).is_some()
}

/// `judged`: the outcome a suggestion's answer comes to.
pub fn judged(answer: &str) -> Value {
    match answer_of(answer) {
        None => json!({ "kind": "dropped", "answer": answer, "rule": "malformed_output" }),
        Some(None) => json!({ "kind": "abstained", "answer": answer }),
        Some(Some(s)) if crate::text::js_trim(&s).is_empty() => {
            json!({ "kind": "abstained", "answer": answer })
        }
        Some(Some(s)) => match judge(&s) {
            Ok(text) => json!({ "kind": "emitted", "text": text, "answer": answer }),
            Err(rule) => json!({ "kind": "dropped", "answer": answer, "rule": rule }),
        },
    }
}

/// `suggestionIn`: a result's data as the answer's text, unwrapped from a structured answer's
/// `message` where the turn asked for one.
pub fn suggestion_in(data: &Value, structured: bool) -> String {
    let text = match data {
        Value::String(s) => s.clone(),
        other => crate::text::json_stringify(other),
    };
    if structured && !is_suggestion_answer(&text) {
        return core_live_output_rs::port::live_message_of(vec![text.clone()]).unwrap_or(text);
    }
    text
}

/// `lastRequestMostlyUncached`.
pub fn mostly_uncached(uncached: f64, cached: f64) -> bool {
    uncached > MAX_UNCACHED_TOKENS && uncached > cached
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_as_the_typescript_does() {
        let said = |s: &str| judged(&json!({ "suggestion": s }).to_string());
        assert_eq!(said("run the tests")["kind"], json!("emitted"));
        assert_eq!(
            said("<reply>run the tests</reply>")["text"],
            json!("run the tests")
        );
        assert_eq!(
            said("Suggestion: run the tests")["text"],
            json!("run the tests")
        );
        assert_eq!(said("nothing to suggest")["rule"], json!("meta_reply"));
        assert_eq!(said("yes.")["kind"], json!("emitted"));
        assert_eq!(said("go")["rule"], json!("too_few_words"));
        assert_eq!(said("thanks, run it")["rule"], json!("praise"));
        assert_eq!(said("Let me run it")["rule"], json!("agent_voice"));
        assert_eq!(
            said("Run it. Then ship")["rule"],
            json!("multiple_sentences")
        );
        assert_eq!(said("note: run it")["rule"], json!("label"));
        assert_eq!(said("[run it]")["rule"], json!("bracketed"));
        assert_eq!(judged("{\"suggestion\": null}")["kind"], json!("abstained"));
        assert_eq!(judged("not json")["rule"], json!("malformed_output"));
        assert_eq!(judged("{}")["rule"], json!("malformed_output"));
    }
}
