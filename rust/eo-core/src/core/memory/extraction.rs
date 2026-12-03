//! Extraction after a run (EO-479), as far as it is synchronous: what a run produced, whether an
//! extraction is asked about it, the event an outcome is recorded as, and what the small model is
//! told (`memory/extraction.ts`). The `memory_extract` side call and the notes it writes through
//! the record (`extractMemory`) are W7d's.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::core::store::Outcome;
use crate::core::store::run_events::list_run_events;
use crate::core::unported::Deps;

use super::js::{get, is_null, items, js_keys, strict_eq, stringify_pretty, text, thrown, truthy};

// recorded-literal: MEMORY_EXTRACTED_EVENT from @eo/core
const MEMORY_EXTRACTED_EVENT: &str = "memory_extracted";
// recorded-literal: MEMORY_NOTE_TOOL_NAME from @eo/core
const MEMORY_NOTE_TOOL_NAME: &str = "memory_note";
// recorded-literal: MIN_EXTRACTION_PROSE_WORDS from @eo/core
const MIN_EXTRACTION_PROSE_WORDS: usize = 50;
// recorded-literal: MEMORY_NOTE_PROJECT_SCOPE from @eo/core
const MEMORY_NOTE_PROJECT_SCOPE: &str = "project";

/// `MEMORY_EXTRACT_SYSTEM`: what the small model is told (EO-511, EO-592, EO-594), word for word;
/// `MEMORY_NOTE_DEFINITION` sits in its third paragraph, as agents writing their own notes are
/// given it.
// recorded-literal: MEMORY_EXTRACT_SYSTEM from memory/extraction.ts
pub const MEMORY_EXTRACT_SYSTEM: &str = r#"You read an AI agent's finished run and pick out what it learned that the next agent on the same project should be told. You are shown the item the run worked on — its title, description and acceptance criteria — so that you can tell the work under way from what is true of the project.

A note is worth writing when a later agent, working on something else in this project, would get something wrong or lose time without it, and would not see it just by reading the code: how to build, run or test the project, and what the usual commands miss; a rule the whole project follows, for any change, not only this one; files that are generated, and from what; a trap that cost time; a decision a person made about how work is done here.

The test a note must pass: would a later agent need this after this item is finished? What stops being true, or stops mattering, once the item is finished is not a note.

So none of these is a note. What is wrong, missing or still to do in the work under way — a defect found in it, a gap it leaves, a check it fails, a fix it still needs — however it is worded, as a rule ("ensure…", "must…") or not: it is put right before the item is finished, or said in the run's answer. Anything that restates what the item asks for — its description or its acceptance criteria, in the same words or others: the item already says it. What the work did or changed, its progress, how many tests passed, and the item's status. What reading the code shows, such as what the code now says or where something is defined.

Nor is a gap the work leaves when it is finished — something it was not asked to do, or left out, that is now missing — or something in the project that is wrong and should be put right, such as a comment or document that says the wrong thing, which a note would only work around. Say either in the run's answer, where whoever reads the work next can judge it: in memory it would be read by agents and seen by nobody. A trap in how the code works, which nobody has said should change, is still a note.

Not a note: "Ensure module-created items remain trial-scoped, or refuse before writing." — a defect in the change under way, gone once it is fixed.
A note: "deleteConversationItem must delete the conversation's rows before its first await; tests expect them gone when the call returns." — a trap for anyone touching that code, after this item as before it.

Look for notes in everything the run said — its final answer, its comments, and what people said on the item. A run often states such a fact only in passing, while saying what it did and why; it is still a fact about the project, and still a note. A run that lists what is wrong with the work under way is talking about this item, not the project: leave out every one of those findings, and keep only a fact among them that a later agent would need after this item is finished.

Many runs teach nothing worth keeping, and then the answer is no notes. When the run does state a fact of the kind above that memory does not hold, write it. At most 5 notes, each one self-contained fact a later agent could act on without having seen this run, at most 1000 characters: what is true and, where the run says, why.

A note: "Locale strings live in `i18n/en.json`, and the build fails on a key used in code but missing there, so add the key in the same change."
Not a note: "Added the export endpoint and its tests." — that is what this run did.
Not a note: "The settings page has a dark-mode toggle." — that is what the code says.

Each note has a scope: "project" for what is true across the whole project, the id of one of the listed workspaces for what is true only of that workspace, or the id of the listed container, where there is one, for what is only true while the work filed under it is in progress — what the other items under it will need after this one is finished, and nobody will once all of it is.

You are shown what memory already holds. Do not repeat an entry, or say again in other words what one already says; a fact memory does not hold is still a note, even beside one that it does. Write a note that corrects an existing entry only when this run plainly shows the entry is wrong, and say what is true now.

A note that corrects an entry names that entry's id in replaces, and EO retires the entry when it writes the note. Name only an entry written by an agent, never one written by a person. Every other note's replaces is empty."#;

/// The run statuses an extraction is made for: the run ended on its own terms.
const EXTRACTED_STATUSES: [&str; 3] = ["succeeded", "failed", "awaiting_input"];

/// `/[\p{L}\p{N}][\p{L}\p{N}'’_-]*/gu`: a word of prose.
static WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}\p{N}][\p{L}\p{N}'’_-]*").unwrap_or_else(|_| unreachable!("a fixed pattern"))
});

fn js_trim(text: &str) -> &str {
    crate::ported::js_trim(text)
}

/// `extractionEvent(outcome)`: the run event an outcome is recorded as, or `null` for a skip.
pub fn extraction_event(outcome: &Value) -> Value {
    match text(outcome, "kind") {
        Some("failed") => json!({
            "type": MEMORY_EXTRACTED_EVENT,
            "outcome": "failed",
            "entryIds": [],
            "dropped": [],
            "reason": format!("{}: {}", super::js::string(outcome, "reason"), super::js::string(outcome, "message")),
        }),
        Some("nothing_to_save") => {
            json!({ "type": MEMORY_EXTRACTED_EVENT, "outcome": "nothing_to_save", "entryIds": [], "dropped": [], "reason": null })
        }
        Some("written") => json!({
            "type": MEMORY_EXTRACTED_EVENT,
            "outcome": "written",
            "entryIds": get(outcome, "entryIds").cloned().unwrap_or(Value::Null),
            "dropped": get(outcome, "dropped").cloned().unwrap_or(Value::Null),
            "reason": null,
        }),
        // `skipped` asked nothing; anything else falls out of the switch as `undefined`.
        Some("skipped") => Value::Null,
        _ => eo_js::undefined_value(),
    }
}

fn tool_call_name(event: &Value) -> Option<String> {
    if text(event, "type") != Some("tool_call") {
        return None;
    }
    let payload = get(event, "payload")?;
    let name = match payload {
        Value::Object(_) => text(payload, "name"),
        _ => None,
    }?;
    (!name.is_empty()).then(|| name.to_owned())
}

fn output_text(event: &Value) -> Option<String> {
    if text(event, "type") != Some("output") {
        return None;
    }
    let payload = get(event, "payload")?;
    let said = match payload {
        Value::Object(_) => text(payload, "text"),
        _ => None,
    }?;
    (!js_trim(said).is_empty()).then(|| said.to_owned())
}

/// Every string in a parsed answer, depth first, objects walked in JavaScript's key order.
fn strings_in(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::String(text) => into.push(text.clone()),
        Value::Array(elements) => elements
            .iter()
            .for_each(|element| strings_in(element, into)),
        Value::Object(fields) => js_keys(fields)
            .into_iter()
            .for_each(|(_, element)| strings_in(element, into)),
        _ => {}
    }
}

fn parsed_result(run: &Value) -> Outcome<Value> {
    core_execution_rs::port::parsed_result_of(get(run, "result").cloned().unwrap_or(Value::Null))
        .map_err(thrown)
}

/// `runProduce(db, run)`: what a run produced, read off its row, its events and the comments it
/// posted.
pub fn run_produce(deps: Deps<'_>, run: &Value) -> Outcome<Value> {
    let run_id = super::js::string(run, "id");
    let events = list_run_events(deps.store, &run_id)?;
    let mut tool_names: Vec<String> = Vec::new();
    for event in items(Some(&events)) {
        if let Some(name) = tool_call_name(event)
            && !tool_names.contains(&name)
        {
            tool_names.push(name);
        }
    }
    let parsed = parsed_result(run)?;
    let last_output = items(Some(&events)).iter().rev().find_map(output_text);
    let final_answer = if parsed.is_null() || crate::core::unported::is_undefined(&parsed) {
        last_output.map_or(Value::Null, Value::String)
    } else if let Value::String(text) = &parsed {
        Value::String(text.clone())
    } else {
        Value::String(stringify_pretty(&parsed))
    };
    let listed = deps.ask(
        "listCommentsForItem",
        vec![get(run, "itemId").cloned().unwrap_or(Value::Null)],
    )?;
    let comments: Vec<Value> = items(Some(&listed))
        .iter()
        .filter(|comment| {
            strict_eq(get(comment, "runId"), get(run, "id"))
                && text(comment, "authorType") == Some("agent")
        })
        .map(|comment| get(comment, "body").cloned().unwrap_or(Value::Null))
        .collect();
    let called = tool_names.iter().any(|name| name == MEMORY_NOTE_TOOL_NAME);
    Ok(
        json!({ "finalAnswer": final_answer, "comments": comments, "toolNames": tool_names, "calledMemoryNote": called }),
    )
}

/// `proseWords(run, produce)`: how many words of prose a run produced.
pub fn prose_words(run: &Value, produce: &Value) -> Outcome<usize> {
    let parsed = parsed_result(run)?;
    let mut answer = Vec::new();
    if parsed.is_null() || crate::core::unported::is_undefined(&parsed) {
        if let Some(Value::String(said)) = get(produce, "finalAnswer") {
            answer.push(said.clone());
        }
    } else {
        strings_in(&parsed, &mut answer);
    }
    for comment in items(get(produce, "comments")) {
        answer.push(super::js::to_string(comment));
    }
    Ok(answer.iter().map(|said| WORD.find_iter(said).count()).sum())
}

/// `extractionSkip(run, item, produce, scopes)`: whether a run is one extraction is asked about,
/// and if not, why not.
pub fn extraction_skip(
    run: &Value,
    item: &Value,
    produce: &Value,
    scopes: &Value,
) -> Outcome<Value> {
    if !is_null(run, "interruption") {
        return Ok(json!("interrupted"));
    }
    if !text(run, "status").is_some_and(|status| EXTRACTED_STATUSES.contains(&status)) {
        return Ok(json!("not_ended"));
    }
    if !is_null(item, "previewAt") {
        return Ok(json!("preview"));
    }
    if truthy(produce, "calledMemoryNote") {
        return Ok(json!("noted_itself"));
    }
    if items(Some(scopes)).is_empty() {
        return Ok(json!("no_scopes"));
    }
    if prose_words(run, produce)? < MIN_EXTRACTION_PROSE_WORDS {
        return Ok(json!("little_prose"));
    }
    Ok(Value::Null)
}

/// `extractionItem(item, shape?)`: the item as the small model is shown it.
pub fn extraction_item(item: &Value, shape: Option<&Value>) -> Outcome<Value> {
    let description = match get(item, "body") {
        Some(Value::String(body)) => js_trim(body).to_owned(),
        _ => String::new(),
    };
    let criteria = core_domain_rs::port::acceptance_criteria_of(
        item.clone(),
        shape.cloned().unwrap_or_else(eo_js::undefined_value),
    )
    .map_err(thrown)?;
    Ok(json!({
        "title": get(item, "title").cloned().unwrap_or(Value::Null),
        "description": if description.is_empty() { Value::Null } else { Value::String(description) },
        "acceptanceCriteria": criteria,
    }))
}

/// `reportedResult(run)`: the `result` a run's parsed answer names, where it names one.
pub fn reported_result(run: &Value) -> Outcome<Value> {
    let parsed = parsed_result(run)?;
    if !parsed.is_object() || crate::core::unported::is_undefined(&parsed) {
        return Ok(Value::Null);
    }
    Ok(match get(&parsed, "result") {
        Some(Value::String(reported)) if !js_trim(reported).is_empty() => json!(reported),
        _ => Value::Null,
    })
}

/// `extractionInput(input)`: what the small model is told — where a note may go, what memory
/// holds, the item, what people said, and the run last.
pub fn extraction_input(input: &Value) -> String {
    let produce = get(input, "produce").unwrap_or(&Value::Null);
    let scopes = items(get(input, "scopes"));
    let s = super::js::to_string;
    let scope_lines: Vec<String> = scopes
        .iter()
        .map(|info| {
            let scope = get(info, "scope").unwrap_or(&Value::Null);
            let name = super::js::string(info, "name");
            match text(scope, "kind") {
                Some("project") => format!("- \"{MEMORY_NOTE_PROJECT_SCOPE}\": the project {name}"),
                Some("workspace") => format!(
                    "- \"{}\": the workspace {name}",
                    super::js::string(scope, "id")
                ),
                _ => format!(
                    "- \"{}\": the container {name}, while the work filed under it is in progress",
                    super::js::string(scope, "id")
                ),
            }
        })
        .collect();
    let name_of = |entry: &Value| -> String {
        let scope = get(entry, "scope").unwrap_or(&Value::Null);
        let info = scopes.iter().find(|candidate| {
            let given = get(candidate, "scope").unwrap_or(&Value::Null);
            strict_eq(get(given, "kind"), get(scope, "kind"))
                && strict_eq(get(given, "id"), get(scope, "id"))
        });
        if text(scope, "kind") == Some("project") {
            MEMORY_NOTE_PROJECT_SCOPE.to_owned()
        } else {
            info.and_then(|info| get(info, "scope"))
                .and_then(|given| get(given, "id"))
                .or_else(|| get(scope, "id"))
                .map_or_else(|| "undefined".into(), s)
        }
    };
    let existing = items(get(input, "existing"));
    let item = get(input, "item").unwrap_or(&Value::Null);
    let criteria = items(get(item, "acceptanceCriteria"));
    let human = items(get(input, "humanComments"));
    let comments = items(get(produce, "comments"));
    let tools = items(get(produce, "toolNames"));
    let mut lines: Vec<String> = vec!["# Where a note may go".into(), String::new()];
    lines.extend(scope_lines);
    lines.extend([
        "".into(),
        "# What memory already holds".into(),
        String::new(),
    ]);
    if existing.is_empty() {
        lines.push("(nothing yet)".into());
    } else {
        lines.extend(existing.iter().map(|entry| {
            let by =
                if get(entry, "source").and_then(|source| text(source, "type")) == Some("person") {
                    "a person"
                } else {
                    "an agent"
                };
            format!(
                "<entry id=\"{}\" scope=\"{}\" by=\"{by}\">\n{}\n</entry>",
                super::js::string(entry, "id"),
                name_of(entry),
                super::js::string(entry, "body")
            )
        }));
    }
    lines.extend([
        String::new(),
        "# The item the run worked on".into(),
        String::new(),
        format!("Title: {}", super::js::string(item, "title")),
        String::new(),
        "## Its description".into(),
        String::new(),
        get(item, "description")
            .filter(|said| !said.is_null())
            .map_or_else(|| "(none)".into(), s),
        String::new(),
        "## Its acceptance criteria".into(),
        String::new(),
    ]);
    if criteria.is_empty() {
        lines.push("(none)".into());
    } else {
        lines.extend(
            criteria
                .iter()
                .map(|criterion| format!("- {}", s(criterion))),
        );
    }
    lines.extend([
        String::new(),
        "# What people said on the item since this agent last ran".into(),
        String::new(),
    ]);
    if human.is_empty() {
        lines.push("(nothing)".into());
    } else {
        lines.extend(
            human
                .iter()
                .map(|body| format!("<comment>\n{}\n</comment>", s(body))),
        );
    }
    let result_key = get(input, "resultKey").filter(|key| !key.is_null());
    lines.extend([
        String::new(),
        "# The run".into(),
        String::new(),
        format!(
            "{} ran the action \"{}\". It ended: {}{}.",
            super::js::string(input, "agentName"),
            super::js::string(input, "action"),
            super::js::string(input, "status"),
            result_key.map_or_else(String::new, |key| format!(
                ", reporting the result \"{}\"",
                s(key)
            ))
        ),
        String::new(),
        "## The comments it posted".into(),
        String::new(),
    ]);
    if comments.is_empty() {
        lines.push("(none)".into());
    } else {
        lines.extend(
            comments
                .iter()
                .map(|body| format!("<comment>\n{}\n</comment>", s(body))),
        );
    }
    lines.extend([
        String::new(),
        "## The tools it used".into(),
        String::new(),
        if tools.is_empty() {
            "(none)".into()
        } else {
            tools.iter().map(s).collect::<Vec<_>>().join(", ")
        },
        String::new(),
        "## Its final answer".into(),
        String::new(),
        get(produce, "finalAnswer").filter(|said| !said.is_null()).map_or_else(|| "(none)".into(), s),
        String::new(),
        "# Your answer".into(),
        String::new(),
        "A note for each fact this run states that a later agent would need after this item is finished and that memory does not already hold — or no notes, when there is none.".into(),
    ]);
    lines.join("\n")
}
