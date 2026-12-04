//! What a memory consolidation is told, and how its rewrites are checked (`memory/consolidation.ts`,
//! EO-480/EO-574/EO-575/EO-596/EO-913): the system prompts of a batch, the skill proposal call, the
//! cross-batch pass and a container's end; the input each is given; the mechanical test of each
//! rewrite's reason (`checkRewriteReasons`); and a `container_done` answer as operations.
//!
//! The cross-batch pass's first call (`mergeCandidatesInput`, `firstLine`) and the batching are
//! `desktop-memory-rs`'s ports of `consolidationBatches.ts`, used as they are.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/memory_consolidation.rs`, replaying
//! `ported-memory-consolidation.json`.

use std::sync::OnceLock;

use serde_json::{Value, json};

use super::js::{get, iso_string, items, less, number, stringify, text};

// recorded-literal: MAX_MEMORY_NOTE_CHARS from @eo/core
const MAX_MEMORY_NOTE_CHARS: usize = 1_000;
// recorded-literal: MAX_SKILL_PROPOSALS from @eo/core
const MAX_SKILL_PROPOSALS: usize = 3;
// recorded-literal: SKILL_PROPOSAL_SECTIONS from @eo/core
pub const SKILL_PROPOSAL_SECTIONS: [&str; 3] = ["Trigger", "Steps", "Verification"];
// recorded-literal: MEMORY_CONSOLIDATION_REWRITE_REASONS from @eo/core
pub const REWRITE_REASONS: [&str; 3] = ["relative_date", "repository_file", "newer_entry"];

/// `EXISTING_SKILL_BODY_MAX_CHARS`: the most of one existing skill's body the proposal call sees.
const EXISTING_SKILL_BODY_MAX_CHARS: usize = 6_000;
/// `EXISTING_SKILLS_MAX`: the most existing skills the proposal call is shown.
pub const EXISTING_SKILLS_MAX: usize = 30;

/// `CONTAINER_DONE_RETIRE_REASON`.
pub const CONTAINER_DONE_RETIRE_REASON: &str =
    "only true while the container's work was in progress";

const RELATIVE_DATE_PHRASES_SAID: &str = "\"today\", \"yesterday\", \"tomorrow\", \"this week\", \"last week\", \"next week\", \"this month\", \"last month\", \"next month\", \"N days ago\", \"N weeks ago\", \"in N days\"";

const MEMORY_TIDY_INTRO: &str = "You tidy the memory an engineering tool keeps for its agents. Each entry is a note an agent wrote about a project or a workspace, for the next agent to read.";

/// `OPERATION_RULES`: what every call that answers with operations is told.
fn operation_rules() -> Vec<String> {
    let reasons = REWRITE_REASONS
        .iter()
        .map(|reason| format!("`{reason}`"))
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        "Answer with the changes to make, not with the entries to keep. Name only what changes: an entry you do not mention stays exactly as it is, so never list an entry just to keep it. There are three operations:".into(),
        "- `retire`: `{ id, reason }` — retire one entry, saying in a few words why.".into(),
        "- `merge`: `{ from, body, contradictsRepositoryFile }` — fold two or more entries (`from` holds at least two ids) into one new entry whose text is `body`.".into(),
        format!("- `rewrite`: `{{ id, body, reason, contradictsRepositoryFile }}` — replace one entry's text with `body`. `reason` is one of {reasons}, and there is no other reason to rewrite an entry: never rewrite one only to shorten it, reword it or tidy its style. EO checks each rewrite against its reason and drops one that fails, leaving the entry as it was:"),
        format!("  - `relative_date`: `body` is the entry exactly as written, with each relative date phrase you replace ({RELATIVE_DATE_PHRASES_SAID}) replaced by the date it means as YYYY-MM-DD, counted from the day the entry was written, and nothing else changed — not a word around it, not the flag."),
        "  - `repository_file`: `body` names the file it agrees with (CLAUDE.md or AGENTS.md) and quotes, word for word, at least one whole line of that file exactly as you were given it, from its first character to its last — a list or quote marker at its start included.".into(),
        "  - `newer_entry`: `body` names the id of the entry you are given that corrects it, one written after it.".into(),
        "Every id you name must be one of the entries you are given, and each id may appear only once in the whole answer — in one retire, one merge's `from`, or one rewrite. An answer with nothing to change has all three lists empty; that is a valid answer, and often the right one.".into(),
        "What to change, and nothing else:".into(),
        format!("- Merge entries that state the same fact into one, keeping every detail any of them adds. Keep each entry you merge or rewrite to one fact, at most {MAX_MEMORY_NOTE_CHARS} characters: an answer with a longer one is refused whole. Entries about one topic that state different facts are not duplicates; leave them as they are."),
        "- Retire what is stale, contradicted by a newer entry, or derivable from the code itself — what an agent would see by reading the repository. Between two entries that disagree, the newer one is current.".into(),
        "- Write relative dates (\"yesterday\", \"last week\", \"3 days ago\") as absolute dates, using the date each entry was written.".into(),
        "- When the workspace's CLAUDE.md or AGENTS.md is given — for a project, those of each of its workspaces — treat it as current: an entry that disagrees with it is rewritten to agree, or retired. The one exception is an entry that is plainly newer than the file and says it corrects it; keep it, and flag it by setting contradictsRepositoryFile to true on the merge or rewrite that carries it — such a rewrite, too, names the file and quotes the line it corrects. An entry already flagged stays flagged unless you change it. Never suggest editing the file.".into(),
        "- Do not invent anything an entry does not say.".into(),
        "- How many entries there are, and how long they are, is no reason to change any of them. A distinct, current, useful entry stays exactly as it is, and a change you are unsure of is better left out.".into(),
    ]
}

/// `MEMORY_CONSOLIDATE_SYSTEM`.
pub fn consolidate_system() -> String {
    let mut lines = vec![MEMORY_TIDY_INTRO.to_owned()];
    lines.extend(operation_rules());
    lines.join("\n")
}

/// `MEMORY_PROPOSE_SKILLS_SYSTEM`.
pub fn propose_skills_system() -> String {
    let sections = SKILL_PROPOSAL_SECTIONS
        .iter()
        .map(|section| format!("`## {section}`"))
        .collect::<Vec<_>>()
        .join(", ");
    [
        "You read the memory an engineering tool keeps for its agents, and propose skills from it. Each entry is a note an agent wrote about a project or a workspace, for the next agent to read; the entries have just been tidied.".to_owned(),
        format!("Answer with up to {MAX_SKILL_PROPOSALS} skills in `skills`. A skill is a procedure — how to run, debug or release something here, step by step — that an agent chooses by its description and reads when it needs it. Propose one only for a procedure that appears again and again across several entries, not for a single fact. When there is none, answer with `skills` empty; most of the time there is none."),
        "- `kind` is `new`, or `improvement` when one of the existing skills you are shown already covers the procedure and the entries add to it or correct it. An improvement names that skill's slug in `target`, uses the same slug, and gives the skill's whole new body. A new skill never reuses an existing skill's slug.".into(),
        "- `slug` is lowercase letters and digits with single hyphens. `name` is what a person calls it. `description` is one line saying when to use it: it is what a model chooses the skill by.".into(),
        "- `scope` is exactly the scope you are told the entries are of.".into(),
        "- `evidence.entryIds` are the ids of the given entries the procedure was seen in, and `evidence.itemIds` the items those entries came from, as each entry is labelled. The skill is created or changed as you propose it, with no person's approval, and its evidence entries leave memory for it, so name only entries that hold the procedure and nothing else worth keeping.".into(),
        format!("- `body` is the SKILL.md body, in markdown, with these sections as headings: {sections} — when to use it, what to do, and how to know it worked."),
        "- Never propose again what a person discarded, or a skill a person archived: not under the same slug, and not as the same procedure under another slug or in other words.".into(),
        "- Do not invent anything an entry does not say.".into(),
    ]
    .join("\n")
}

/// `MEMORY_CROSS_BATCH_MERGE_SYSTEM`.
pub fn cross_batch_merge_system() -> String {
    let mut lines = vec![
        MEMORY_TIDY_INTRO.to_owned(),
        "The scope was tidied in batches, so entries that say the same thing may have been in different batches and never seen side by side. The entries you are given were picked from across those batches, in groups, as possible duplicates of one another. Merge those that state the same fact; leave alone those that only look alike, or state different facts about one topic. A group is a suggestion: you may merge part of one, or entries from two.".to_owned(),
    ];
    lines.extend(operation_rules());
    lines.join("\n")
}

/// `MEMORY_CONTAINER_DONE_SYSTEM`.
pub fn container_done_system() -> String {
    [
        "You tidy the memory an engineering tool keeps for its agents. The entries you are given were written by agents for the work filed under one container item: what the items under it needed from one another while that work was in progress. That work is now finished, every item under it done, so the container's memory ends here.".to_owned(),
        "Answer with `keep`: the facts from these entries that will still be true, and still matter, to a later agent working on something else in the project now that this work is finished — how to build, run or test the project, a rule the whole project follows, a trap in how the code works. Each becomes an entry of the project. Every entry you do not draw a kept fact from is retired.".into(),
        "- Each kept fact is `{ from, body }`: `from` holds the ids of the entries it is drawn from — one, or several that say parts of one thing — and `body` is the fact, standing on its own.".into(),
        format!("- Keep each fact to one fact, at most {MAX_MEMORY_NOTE_CHARS} characters: an answer with a longer one is refused whole. Two facts are two kept entries, so each can reach the run it bears on without the other."),
        "- Leave out what was only true while the work was in progress: who was doing what, what was still to do, what was missing or wrong in the work, maps of code that was being written, findings about a change. They mattered to the items under the container, and nobody will need them now.".into(),
        "- Every id you name must be one of the entries you are given, and each id may appear in only one kept fact's `from`. Keeping nothing is a valid answer, and retires them all.".into(),
        "- When you rewrite, write relative dates and times (\"yesterday\", \"last week\") as absolute dates, using the date each entry was written.".into(),
        "- Do not invent anything an entry does not say. A fact you are unsure will still hold is better left out.".into(),
    ]
    .join("\n")
}

/// `MEMORY_MERGE_CANDIDATES_SYSTEM` (`consolidationBatches.ts`).
pub fn merge_candidates_system() -> String {
    [
        "You look for duplicates in the memory an engineering tool keeps for its agents. Each entry is a note an agent wrote about a project or a workspace, for the next agent to read.",
        "The entries were tidied in batches, so two that say the same thing may have been in different batches and never seen side by side. You are shown each entry's id and its first line only.",
        "Answer with `groups`: each `{ ids }` lists two or more entries whose first lines suggest they say the same thing, or parts of one thing, and could be merged into one. Each id may appear in only one group, and only ids you are shown.",
        "A later step reads the full text of what you pick and decides what to merge, and it can read at most 30 entries: pick the likeliest duplicates first. An answer with no groups is a valid answer.",
    ]
    .join("\n")
}

// ── JavaScript's strings, as the prompts measure and cut them ──

/// `text.length`: UTF-16 code units.
fn len16(text: &str) -> usize {
    super::js::length(text)
}

/// `text.slice(0, end)`, on UTF-16 code units (a pair cut in half loses its half).
fn slice16(text: &str, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(end).collect();
    String::from_utf16_lossy(&units)
}

/// `isoDay(at)`: `new Date(at).toISOString().slice(0, 10)`.
fn iso_day(at: f64) -> String {
    iso_string(at).chars().take(10).collect()
}

/// `charsOf(entries)`.
fn chars_of(entries: &[Value]) -> usize {
    entries
        .iter()
        .map(|entry| len16(text(entry, "body").unwrap_or_default()))
        .sum()
}

/// `[...entries].sort((a, b) => a.createdAt - b.createdAt || (a.id < b.id ? -1 : 1))`.
fn oldest_first(entries: &[Value]) -> Vec<&Value> {
    let mut sorted: Vec<&Value> = entries.iter().collect();
    sorted.sort_by(|a, b| {
        let by_age = number(a, "createdAt") - number(b, "createdAt");
        if by_age != 0.0 && !by_age.is_nan() {
            return by_age
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal);
        }
        if less(
            text(a, "id").unwrap_or_default(),
            text(b, "id").unwrap_or_default(),
        ) {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        }
    });
    sorted
}

/// A `Map` or `Set` argument's entries, as rust/RULES.md marks them (`{ "$map": [[k, v], …] }`).
pub fn marked_map(value: Option<&Value>) -> Vec<(String, Vec<String>)> {
    items(value.and_then(|value| value.get("$map")))
        .iter()
        .map(|pair| {
            (
                pair[0].as_str().unwrap_or_default().to_owned(),
                items(pair.get(1))
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .collect()
}

/// `{ "$set": […] }`'s strings.
fn marked_set(value: Option<&Value>) -> Option<Vec<String>> {
    value.and_then(|value| value.get("$set")).map(|set| {
        items(Some(set))
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

/// `entryLines(entries, likelyDuplicates, fresh)`: each entry with its id, its day, the item it
/// came from and its flag, oldest first, and the marks it carries.
fn entry_lines(
    entries: &[Value],
    likely: &[(String, Vec<String>)],
    fresh: Option<&[String]>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in oldest_first(entries) {
        let id = text(entry, "id").unwrap_or_default();
        let source = get(entry, "source").unwrap_or(&Value::Null);
        let item = match (text(source, "type"), get(source, "itemId")) {
            (Some("run"), Some(item)) if !item.is_null() => {
                format!("; from item {}", super::js::to_string(item))
            }
            _ => String::new(),
        };
        let alike = likely
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, others)| others.clone())
            .unwrap_or_default();
        let duplicate = if alike.is_empty() {
            String::new()
        } else {
            format!("; likely a duplicate of {}", alike.join(", "))
        };
        let is_new = if fresh.is_some_and(|fresh| fresh.iter().any(|held| held == id)) {
            "; new since the last consolidation"
        } else {
            ""
        };
        let flagged = if super::js::truthy(entry, "contradictsRepositoryFile") {
            "; already flagged as correcting the repository file"
        } else {
            ""
        };
        lines.push(String::new());
        lines.push(format!(
            "### {id} (written {}{item}{is_new}{flagged}{duplicate})",
            iso_day(number(entry, "createdAt"))
        ));
        lines.push(text(entry, "body").unwrap_or_default().to_owned());
    }
    lines
}

const LIKELY_DUPLICATES_NOTE: &str = "Entries marked \"likely a duplicate of\" were found by EO, without reading them, to share most of their wording with the entries named. Read each such set first: merge those that state the same fact, keeping every fact any of them adds; leave apart those that only look alike.";

/// `consolidationInput(input)`: today, the entries with their ids and dates, and the workspace's
/// files. `likelyDuplicates` is a `$map` marker; `batch.fresh` a `$set` one.
pub fn consolidation_input(input: &Value) -> String {
    let entries = items(get(input, "entries"));
    let label = super::js::string(input, "scopeLabel");
    let mut lines = vec![format!("Today is {}.", iso_day(number(input, "now")))];
    let batch = get(input, "batch").filter(|batch| !batch.is_null());
    let fresh = batch.and_then(|batch| marked_set(get(batch, "fresh")));
    let count = entries.len();
    let chars = chars_of(entries);
    match batch {
        Some(batch) if fresh.is_some() => {
            let of = if number(batch, "count") > 1.0 {
                format!(
                    ": batch {} of {}",
                    super::js::string(batch, "index"),
                    super::js::string(batch, "count")
                )
            } else {
                String::new()
            };
            lines.push(format!("These are {count} of the agent-written memory entries of {label}, {chars} characters{of}. Those marked \"new since the last consolidation\" were written or changed since the scope was last tidied; each is given with the existing entries most like it, which it may repeat, correct or be corrected by."));
            lines.push(format!("The scope's agents hold {} entries in {} characters; the rest were tidied before and are not part of this, so change only these.", super::js::string(batch, "scopeEntries"), super::js::string(batch, "scopeChars")));
        }
        Some(batch) => {
            lines.push(format!("These are {count} of the agent-written memory entries of {label}, {chars} characters: batch {} of {}, chosen so that entries alike tend to share one.", super::js::string(batch, "index"), super::js::string(batch, "count")));
            lines.push(format!("The scope's agents hold {} entries in {} characters; the others are consolidated in their own batches, so change only these.", super::js::string(batch, "scopeEntries"), super::js::string(batch, "scopeChars")));
        }
        None => lines.push(format!(
            "These are the agent-written memory entries of {label}: {count} entries, {chars} characters."
        )),
    }
    let given: Vec<&str> = entries
        .iter()
        .map(|entry| text(entry, "id").unwrap_or_default())
        .collect();
    let mut marks: Vec<(String, Vec<String>)> = Vec::new();
    for (id, others) in marked_map(get(input, "likelyDuplicates")) {
        let here: Vec<String> = others
            .into_iter()
            .filter(|other| given.contains(&other.as_str()))
            .collect();
        if given.contains(&id.as_str()) && !here.is_empty() {
            match marks.iter_mut().find(|(held, _)| *held == id) {
                Some((_, held)) => *held = here,
                None => marks.push((id, here)),
            }
        }
    }
    if !marks.is_empty() {
        lines.push(LIKELY_DUPLICATES_NOTE.into());
    }
    lines.push(String::new());
    lines.push("## Entries".into());
    lines.extend(entry_lines(entries, &marks, fresh.as_deref()));
    for file in items(get(input, "repositoryFiles")) {
        let whose = match get(file, "workspace") {
            None => "The workspace's".to_owned(),
            Some(workspace) => format!("The workspace {}'s", stringify(workspace)),
        };
        let cut = if super::js::truthy(file, "truncated") {
            " (cut short to fit)"
        } else {
            ""
        };
        lines.push(String::new());
        lines.push(format!(
            "## {whose} {}{cut}",
            text(file, "name").unwrap_or_default()
        ));
        lines.push(text(file, "text").unwrap_or_default().to_owned());
    }
    lines.join("\n")
}

/// `skillProposalsInput(input)`.
pub fn skill_proposals_input(input: &Value) -> String {
    let entries = items(get(input, "entries"));
    let scope = get(input, "scope").unwrap_or(&Value::Null);
    let mut lines = vec![
        format!("Today is {}.", iso_day(number(input, "now"))),
        format!(
            "These are the agent-written memory entries of {}: {} entries, {} characters.",
            super::js::string(input, "scopeLabel"),
            entries.len(),
            chars_of(entries)
        ),
        format!(
            "The scope they are of, as a skill proposal's `scope` names it: {}.",
            stringify(&json!({ "kind": scope["kind"], "id": scope["id"] }))
        ),
        String::new(),
        "## Entries".into(),
    ];
    lines.extend(entry_lines(entries, &[], None));
    let skills: Vec<&Value> = items(get(input, "skills"))
        .iter()
        .take(EXISTING_SKILLS_MAX)
        .collect();
    lines.push(String::new());
    lines.push("## Existing skills".into());
    lines.push(if skills.is_empty() {
        "None yet.".into()
    } else {
        "A proposal may improve one of these; a new one may not reuse their slugs.".into()
    });
    for skill in skills {
        let body = text(skill, "body").unwrap_or_default();
        let cut = if len16(body) > EXISTING_SKILL_BODY_MAX_CHARS {
            "; body cut short"
        } else {
            ""
        };
        lines.push(String::new());
        lines.push(format!(
            "### {} ({}{cut})",
            super::js::string(skill, "slug"),
            super::js::string(skill, "scopeLabel")
        ));
        lines.push(super::js::string(skill, "description"));
        lines.push(String::new());
        lines.push(slice16(body, EXISTING_SKILL_BODY_MAX_CHARS));
    }
    let discarded = items(get(input, "discarded"));
    if !discarded.is_empty() {
        lines.push(String::new());
        lines.push("## Skill proposals a person discarded".into());
        lines.push("A person turned these down: discarded the proposal, or archived the skill a consolidation made. Do not propose them again — not under the same slug, and not as the same procedure under another slug or in other words. EO will not apply a proposal with one of these slugs.".into());
        lines.push(String::new());
        for proposal in discarded {
            lines.push(format!(
                "- `{}`: {}",
                super::js::string(proposal, "slug"),
                super::js::string(proposal, "description")
            ));
        }
    }
    lines.join("\n")
}

/// `crossBatchMergeInput(input)`: the picked entries, group by group.
pub fn cross_batch_merge_input(input: &Value) -> String {
    let groups = items(get(input, "groups"));
    let entries: Vec<Value> = groups
        .iter()
        .flat_map(|group| items(Some(group)).iter().cloned())
        .collect();
    let mut lines = vec![
        format!("Today is {}.", iso_day(number(input, "now"))),
        format!(
            "These are {} of the agent-written memory entries of {}, {} characters, in {} groups of possible duplicates.",
            entries.len(),
            super::js::string(input, "scopeLabel"),
            chars_of(&entries),
            groups.len()
        ),
    ];
    for (at, group) in groups.iter().enumerate() {
        lines.push(String::new());
        lines.push(format!("## Possible duplicates {}", at + 1));
        lines.extend(entry_lines(items(Some(group)), &[], None));
    }
    lines.join("\n")
}

/// `containerDoneInput(input)`.
pub fn container_done_input(input: &Value) -> String {
    let entries = items(get(input, "entries"));
    let batch = get(input, "batch").filter(|batch| !batch.is_null());
    let mut lines = vec![
        format!("Today is {}.", iso_day(number(input, "now"))),
        format!(
            "The work filed under {} is finished. What will still hold goes to {}; the rest is retired.",
            super::js::string(input, "containerLabel"),
            super::js::string(input, "projectLabel")
        ),
        match batch {
            Some(batch) => format!(
                "These are {} of the {} agent-written entries of its memory: batch {} of {}. The others are in their own batches, so name only these.",
                entries.len(),
                super::js::string(batch, "scopeEntries"),
                super::js::string(batch, "index"),
                super::js::string(batch, "count")
            ),
            None => format!(
                "These are the agent-written entries of its memory: {} entries, {} characters.",
                entries.len(),
                chars_of(entries)
            ),
        },
        String::new(),
        "## Entries".into(),
    ];
    lines.extend(entry_lines(entries, &[], None));
    lines.join("\n")
}

/// `containerDoneOperations(sent, answer)`: a fact drawn from several entries is a merge, one
/// drawn from one a rewrite, and every entry given that no kept fact is drawn from is retired.
pub fn container_done_operations(sent: &[Value], answer: &Value) -> Value {
    let keep = items(get(answer, "keep"));
    let kept: Vec<&Value> = keep
        .iter()
        .flat_map(|keep| items(get(keep, "from")).iter())
        .collect();
    let retire: Vec<Value> = sent
        .iter()
        .filter(|entry| !kept.iter().any(|id| Some(*id) == get(entry, "id")))
        .map(|entry| json!({ "id": entry["id"], "reason": CONTAINER_DONE_RETIRE_REASON }))
        .collect();
    let merge: Vec<Value> = keep
        .iter()
        .filter(|keep| items(get(keep, "from")).len() > 1)
        .map(|keep| json!({ "from": keep["from"], "body": keep["body"], "contradictsRepositoryFile": false }))
        .collect();
    let rewrite: Vec<Value> = keep
        .iter()
        .filter(|keep| items(get(keep, "from")).len() == 1)
        .map(|keep| json!({ "id": keep["from"][0], "body": keep["body"], "contradictsRepositoryFile": false }))
        .collect();
    json!({ "retire": retire, "merge": merge, "rewrite": rewrite })
}

// ── The rewrite reasons (EO-913) ──

/// Whether `c` is `[\p{L}\p{N}_]` (or, with `hyphen`, `[\p{L}\p{N}_-]`): what a whole word or
/// a whole id may not touch.
fn word_char(c: char, hyphen: bool) -> bool {
    static WORD: OnceLock<regex::Regex> = OnceLock::new();
    if c == '_' || (hyphen && c == '-') {
        return true;
    }
    let word = WORD.get_or_init(|| {
        regex::Regex::new(r"^[\p{L}\p{N}]$").unwrap_or_else(|_| unreachable!("a fixed pattern"))
    });
    let mut buffer = [0; 4];
    word.is_match(c.encode_utf8(&mut buffer))
}

/// `c` folded as `/iu` folds it, for an ASCII letter of a phrase.
fn folds_to(c: char, letter: char) -> bool {
    match c {
        '\u{212A}' => letter == 'k',
        '\u{17F}' => letter == 's',
        _ => c.is_ascii() && c.to_ascii_lowercase() == letter,
    }
}

/// Every end at which `word` (lower-case ASCII) matches at `at`, ignoring case.
fn word_at(chars: &[char], at: usize, word: &str) -> Option<usize> {
    let mut end = at;
    for letter in word.chars() {
        if !chars.get(end).is_some_and(|c| folds_to(*c, letter)) {
            return None;
        }
        end += 1;
    }
    Some(end)
}

/// `\s+`, greedy: every end, longest first.
fn spaces_at(chars: &[char], at: usize) -> Vec<usize> {
    let mut end = at;
    while chars.get(end).is_some_and(|c| eo_js::is_js_whitespace(*c)) {
        end += 1;
    }
    (at + 1..=end).rev().collect()
}

/// `\d+`, greedy: every end, longest first.
fn digits_at(chars: &[char], at: usize) -> Vec<usize> {
    let mut end = at;
    while chars.get(end).is_some_and(char::is_ascii_digit) {
        end += 1;
    }
    (at + 1..=end).rev().collect()
}

/// Ends of `word` then an optional `s`, the `s` tried first.
fn plural_at(chars: &[char], at: usize, word: &str) -> Vec<usize> {
    let Some(end) = word_at(chars, at, word) else {
        return Vec::new();
    };
    let mut ends = Vec::new();
    if chars.get(end).is_some_and(|c| folds_to(*c, 's')) {
        ends.push(end + 1);
    }
    ends.push(end);
    ends
}

/// The ends `RELATIVE_DATE_PHRASE`'s first alternative may match at `at`, in the order the
/// regular expression tries them.
fn first_alternative(chars: &[char], at: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    for word in ["today", "yesterday", "tomorrow"] {
        ends.extend(word_at(chars, at, word));
    }
    for lead in ["this", "last", "next"] {
        let Some(after) = word_at(chars, at, lead) else {
            continue;
        };
        for space in spaces_at(chars, after) {
            for unit in ["week", "month"] {
                ends.extend(word_at(chars, space, unit));
            }
        }
    }
    if let Some(after) = word_at(chars, at, "in") {
        for space in spaces_at(chars, after) {
            for number in digits_at(chars, space) {
                for gap in spaces_at(chars, number) {
                    ends.extend(plural_at(chars, gap, "day"));
                }
            }
        }
    }
    ends
}

/// The ends the second alternative (`\d+\s+(?:days?|weeks?)\s+ago`) may match at `at`.
fn second_alternative(chars: &[char], at: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    for number in digits_at(chars, at) {
        for gap in spaces_at(chars, number) {
            let mut units = plural_at(chars, gap, "day");
            units.extend(plural_at(chars, gap, "week"));
            for unit in units {
                for space in spaces_at(chars, unit) {
                    ends.extend(word_at(chars, space, "ago"));
                }
            }
        }
    }
    ends
}

/// `original.matchAll(RELATIVE_DATE_PHRASE)`: each phrase as its start and end, in characters.
fn relative_date_phrases(chars: &[char]) -> Vec<(usize, usize)> {
    let touches = |at: usize| at > 0 && word_char(chars[at - 1], false);
    let free_after = |end: usize| !chars.get(end).is_some_and(|c| word_char(*c, false));
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let mut matched = None;
        if !touches(at) {
            matched = first_alternative(chars, at)
                .into_iter()
                .find(|end| free_after(*end));
            // `(?<!\d[.,])`: not the tail of a decimal or a grouped number.
            let after_number =
                at >= 2 && chars[at - 2].is_ascii_digit() && matches!(chars[at - 1], '.' | ',');
            if matched.is_none() && !after_number {
                matched = second_alternative(chars, at)
                    .into_iter()
                    .find(|end| free_after(*end));
            }
        }
        match matched {
            Some(end) => {
                found.push((at, end));
                at = end;
            }
            None => at += 1,
        }
    }
    found
}

/// `isIsoDate(text)`: a real calendar date written YYYY-MM-DD.
fn is_iso_date(text: &[char]) -> bool {
    let digits = |from: usize, to: usize| -> Option<i64> {
        text[from..to]
            .iter()
            .collect::<String>()
            .parse::<i64>()
            .ok()
    };
    let (Some(year), Some(month), Some(day)) = (digits(0, 4), digits(5, 7), digits(8, 10)) else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// `\d{4}-\d{2}-\d{2}` at `at`.
fn date_at(chars: &[char], at: usize) -> Option<usize> {
    let shape = "dddd-dd-dd";
    for (offset, expected) in shape.chars().enumerate() {
        let c = chars.get(at + offset)?;
        let fits = if expected == 'd' {
            c.is_ascii_digit()
        } else {
            *c == '-'
        };
        if !fits {
            return None;
        }
    }
    Some(at + shape.len())
}

/// The first match of `^lit0(?:p0|(date))lit1(?:p1|(date))…litN$` against `rewrite`, in the
/// order the regular expression tries it: each slot's dates, `None` for a phrase kept.
fn match_slots(
    rewrite: &[char],
    at: usize,
    literals: &[Vec<char>],
    phrases: &[Vec<char>],
    dates: &mut Vec<Option<(usize, usize)>>,
) -> bool {
    let slot = dates.len();
    let literal = &literals[slot];
    if rewrite.len() < at + literal.len() || rewrite[at..at + literal.len()] != literal[..] {
        return false;
    }
    let at = at + literal.len();
    if slot == phrases.len() {
        return at == rewrite.len();
    }
    let phrase = &phrases[slot];
    if rewrite.len() >= at + phrase.len() && rewrite[at..at + phrase.len()] == phrase[..] {
        dates.push(None);
        if match_slots(rewrite, at + phrase.len(), literals, phrases, dates) {
            return true;
        }
        dates.pop();
    }
    if let Some(end) = date_at(rewrite, at) {
        dates.push(Some((at, end)));
        if match_slots(rewrite, end, literals, phrases, dates) {
            return true;
        }
        dates.pop();
    }
    false
}

/// `replacesRelativeDate(original, rewrite)` (a): the original with one or more of its relative
/// date phrases replaced by a YYYY-MM-DD date, and nothing else changed.
pub fn replaces_relative_date(original: &str, rewrite: &str) -> bool {
    let chars: Vec<char> = original.chars().collect();
    let found = relative_date_phrases(&chars);
    if found.is_empty() {
        return false;
    }
    let mut literals = Vec::new();
    let mut phrases = Vec::new();
    let mut at = 0;
    for (start, end) in &found {
        literals.push(chars[at..*start].to_vec());
        phrases.push(chars[*start..*end].to_vec());
        at = *end;
    }
    literals.push(chars[at..].to_vec());
    let rewritten: Vec<char> = rewrite.chars().collect();
    let mut dates = Vec::new();
    if !match_slots(&rewritten, 0, &literals, &phrases, &mut dates) {
        return false;
    }
    let dates: Vec<(usize, usize)> = dates.into_iter().flatten().collect();
    !dates.is_empty()
        && dates
            .iter()
            .all(|(start, end)| is_iso_date(&rewritten[*start..*end]))
}

/// `quotesRepositoryFile(rewrite, files)` (b): it names one of the files and quotes a whole line
/// of it, verbatim.
pub fn quotes_repository_file(rewrite: &str, files: &[Value]) -> bool {
    files.iter().any(|file| {
        let name = text(file, "name").unwrap_or_default();
        rewrite.contains(name)
            && text(file, "text")
                .unwrap_or_default()
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .any(|line| {
                    let quote = crate::ported::js_trim(line);
                    !quote.is_empty() && rewrite.contains(quote)
                })
    })
}

/// `namesId(text, id)`: `id` as a whole token, not run on into letters, digits, `-` or `_`.
fn names_id(text: &str, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = id.chars().collect();
    (0..chars.len()).any(|at| {
        chars.len() >= at + wanted.len()
            && chars[at..at + wanted.len()] == wanted[..]
            && !(at > 0 && word_char(chars[at - 1], true))
            && !chars
                .get(at + wanted.len())
                .is_some_and(|c| word_char(*c, true))
    })
}

/// `namesNewerEntry(original, rewrite, given)` (c): it names the id of a given entry, other than
/// the original, written after it.
pub fn names_newer_entry(original: &Value, rewrite: &str, given: &[Value]) -> bool {
    given.iter().any(|entry| {
        get(entry, "id") != get(original, "id")
            && number(entry, "createdAt") > number(original, "createdAt")
            && names_id(rewrite, text(entry, "id").unwrap_or_default())
    })
}

/// `rewriteReasonProblem(rewrite, evidence)`: why its reason does not hold, or `None`.
pub fn rewrite_reason_problem(rewrite: &Value, evidence: &Value) -> Option<&'static str> {
    let given = items(get(evidence, "given"));
    let Some(original) = given
        .iter()
        .find(|entry| get(entry, "id") == get(rewrite, "id"))
    else {
        return Some("names an entry it was not given");
    };
    let body = text(rewrite, "body").unwrap_or_default();
    match text(rewrite, "reason") {
        Some("relative_date") => {
            if get(rewrite, "contradictsRepositoryFile")
                != get(original, "contradictsRepositoryFile")
            {
                return Some(
                    "a relative date made absolute changes nothing else, the flag included",
                );
            }
            (!replaces_relative_date(text(original, "body").unwrap_or_default(), body)).then_some(
                "is not the entry with a relative date phrase replaced by a YYYY-MM-DD date",
            )
        }
        Some("repository_file") => {
            (!quotes_repository_file(body, items(get(evidence, "repositoryFiles"))))
                .then_some("does not name a repository file it was given and quote a line of it")
        }
        Some("newer_entry") => (!names_newer_entry(original, body, given))
            .then_some("does not name a newer entry it was given"),
        _ => None,
    }
}

/// `checkRewriteReasons(answer, evidence)`: the answer with each rewrite whose reason does not
/// hold taken out, and those dropped with why (`{ answer, dropped }`).
pub fn check_rewrite_reasons(answer: &Value, evidence: &Value) -> Value {
    let mut dropped = Vec::new();
    let mut kept = Vec::new();
    for rewrite in items(get(answer, "rewrite")) {
        match rewrite_reason_problem(rewrite, evidence) {
            Some(problem) => dropped.push(
                json!({ "id": rewrite["id"], "reason": rewrite["reason"], "problem": problem }),
            ),
            None => kept.push(rewrite.clone()),
        }
    }
    let mut checked = answer.clone();
    if let Some(fields) = checked.as_object_mut() {
        fields.insert("rewrite".into(), Value::Array(kept));
    }
    json!({ "answer": checked, "dropped": dropped })
}

/// `droppedRewritesNote(dropped)`: said on the row about the rewrites dropped, or `None`.
pub fn dropped_rewrites_note(dropped: &[Value]) -> Option<String> {
    if dropped.is_empty() {
        return None;
    }
    let each = dropped
        .iter()
        .map(|drop| {
            format!(
                "{} (`{}`: {})",
                super::js::string(drop, "id"),
                super::js::string(drop, "reason"),
                super::js::string(drop, "problem")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let one = dropped.len() == 1;
    Some(format!(
        "{} {} dropped because {} not hold, and {} as written: {each}.",
        dropped.len(),
        if one { "rewrite was" } else { "rewrites were" },
        if one {
            "its reason did"
        } else {
            "their reasons did"
        },
        if one {
            "its entry stays"
        } else {
            "their entries stay"
        },
    ))
}
