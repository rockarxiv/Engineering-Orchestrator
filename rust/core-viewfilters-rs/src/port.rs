//! The Rust port of `packages/core/src/viewFilters.ts`: what the item list, the board, the
//! archive, the Agents screen and the Inbox are showing, and in what order.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers (or throws) as the original does. `sortItems` stays in
//! TypeScript, because it takes a function; `compareKeys`, which it sorts by, is here.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Value, json};

/// The absence of a value is a real answer to "which parent".
const NO_VALUE_FACET: &str = "__none__";
/// A facet that is set to everything is a facet that is not set.
const ANY: &str = "all";
/// The facet names the item list publishes.
const ITEM_FACETS: [&str; 7] = [
    "type",
    "parent",
    "pipeline",
    "step",
    "repository",
    "status",
    "attention",
];
/// Every column the item list can be ordered by.
const ITEM_SORT_KEYS: [&str; 10] = [
    "key",
    "title",
    "type",
    "step",
    "pipeline",
    "repository",
    "assignee",
    "status",
    "priority",
    "updated",
];
/// The board's and the archive's step-id facet.
const STEP_ID_FACET: &str = "step";
/// The board's and the archive's job facet.
const JOB_ID_FACET: &str = "job";

fn str_value(s: &str) -> Js<'static> {
    Js::owned(Value::from(s))
}

/// `value.method(...)` on a value that must be a string.
fn string_for(value: &Js<'_>, name: &str, method: &str) -> Result<String, String> {
    if value.is_nullish() {
        value.get(method)?;
    }
    value
        .as_string()
        .ok_or_else(|| format!("TypeError: {name}.{method} is not a function"))
}

/// `filter.text.trim().toLowerCase()`.
fn needle(filter: &Js<'_>) -> Result<String, String> {
    let text = string_for(&filter.get("text")?, "filter.text", "trim")?;
    Ok(text.trim_matches(is_js_whitespace).to_lowercase())
}

/// `haystack.toLowerCase().includes(needle)`.
fn lower_includes(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

/// Port of `runStatusKeyOf` (`packages/core/src/viewFilters.ts:53`).
pub fn run_status_key_of(latest_run_status: Value) -> Result<String, String> {
    Ok(status_key(&Js::of(&latest_run_status)).into())
}

fn status_key(status: &Js<'_>) -> &'static str {
    let is = |s: &str| status.is_str(s);
    if is("running") || is("queued") {
        "running"
    } else if is("awaiting_input") {
        "paused"
    } else if is("succeeded") {
        "done"
    } else if is("failed") || is("orphaned") {
        "failed"
    } else {
        "idle"
    }
}

/// `filter.facets[name]`.
fn raw_facet(filter: &Js<'_>, name: &str) -> Result<Js<'static>, String> {
    Ok(Js::owned(filter.get("facets")?.get(name)?.to_value()))
}

/// `facet(filter, name)`: unset and empty both mean `all`.
fn facet(filter: &Js<'_>, name: &str) -> Result<Js<'static>, String> {
    let value = raw_facet(filter, name)?;
    Ok(if value.is_undefined() || value.is_str("") {
        str_value(ANY)
    } else {
        value
    })
}

/// `facet(filter, name) !== ANY`, and the facet.
fn set_facet(filter: &Js<'_>, name: &str) -> Result<Option<Js<'static>>, String> {
    let value = facet(filter, name)?;
    Ok((!value.is_str(ANY)).then_some(value))
}

/// `(value ?? NO_VALUE_FACET) !== wanted`.
fn differs_or_none(value: &Js<'_>, wanted: &Js<'_>) -> bool {
    if value.is_nullish() {
        !wanted.is_str(NO_VALUE_FACET)
    } else {
        !value.strict_eq(wanted)
    }
}

/// Port of `matchesItemFilter` (`packages/core/src/viewFilters.ts:107`).
pub fn matches_item_filter(item: Value, filter: Value) -> Result<bool, String> {
    let (item, filter) = (Js::of(&item), Js::of(&filter));
    if let Some(wanted) = set_facet(&filter, "type")? {
        if !item.get("type")?.strict_eq(&wanted) {
            return Ok(false);
        }
    }
    for (name, field) in [("parent", "parentId"), ("pipeline", "pipelineId")] {
        if let Some(wanted) = set_facet(&filter, name)? {
            if differs_or_none(&item.get(field)?, &wanted) {
                return Ok(false);
            }
        }
    }
    if let Some(wanted) = set_facet(&filter, "step")? {
        if item.get("stepId")?.is_null() || !item.get("stepName")?.strict_eq(&wanted) {
            return Ok(false);
        }
    }
    if let Some(wanted) = set_facet(&filter, "repository")? {
        if differs_or_none(&item.get("repositoryId")?, &wanted) {
            return Ok(false);
        }
    }
    if let Some(wanted) = set_facet(&filter, "status")? {
        if !wanted.is_str(status_key(&item.get("latestRunStatus")?)) {
            return Ok(false);
        }
    }
    if facet(&filter, "attention")?.is_str("true") && !item.get("needsAttention")?.truthy() {
        return Ok(false);
    }

    let needle = needle(&filter)?;
    if needle.is_empty() {
        return Ok(true);
    }

    let git = item.get("git")?;
    if git.is_nullish() {
        return Err(format!(
            "TypeError: Cannot destructure property 'branch' of 'item.git' as it is {}.",
            if git.is_null() { "null" } else { "undefined" }
        ));
    }
    let branch = git.get("branch")?.to_value();
    let mut fields = Vec::new();
    for name in ["key", "title"] {
        fields.push(item.get(name)?.to_value());
    }
    fields.push(branch);
    for name in ["assigneeName", "parentTitle", "repositoryName", "jiraKey"] {
        fields.push(item.get(name)?.to_value());
    }
    for field in &fields {
        let field = Js::of(field);
        if !field.is_nullish()
            && lower_includes(&string_for(&field, "field", "toLowerCase")?, &needle)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Port of `isEmptyItemFilter` (`packages/core/src/viewFilters.ts:140`).
pub fn is_empty_item_filter(filter: Value) -> Result<bool, String> {
    let filter = Js::of(&filter);
    let text = string_for(&filter.get("text")?, "filter.text", "trim")?;
    if !text.trim_matches(is_js_whitespace).is_empty() {
        return Ok(false);
    }
    for name in ITEM_FACETS {
        if !facet(&filter, name)?.is_str(ANY) && !facet(&filter, name)?.is_str("false") {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `KEY_PARTS.exec(key)`, `/^(.*?)(\d+)$/`: the prefix and the trailing digits.
fn key_parts(key: &str) -> Option<(&str, &str)> {
    let prefix = key.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &key[prefix.len()..];
    let terminator = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    (!digits.is_empty() && !prefix.contains(terminator)).then_some((prefix, digits))
}

/// Port of `compareKeys` (`packages/core/src/viewFilters.ts:170`).
pub fn compare_keys(a: String, b: String) -> Result<f64, String> {
    if let (Some((lp, ld)), Some((rp, rd))) = (key_parts(&a), key_parts(&b)) {
        if lp == rp {
            return Ok(eo_js::string_to_number(ld) - eo_js::string_to_number(rd));
        }
    }
    Ok(collate(&a, &b))
}

/// Port of `parseItemSort` (`packages/core/src/viewFilters.ts:239`).
pub fn parse_item_sort(sort: Value) -> Result<Value, String> {
    let sort = Js::of(&sort);
    if sort.is_null() {
        return Ok(Value::Null);
    }
    let sort = string_for(&sort, "sort", "split")?;
    let mut parts = sort.split(':');
    let (column, direction) = (parts.next(), parts.next());
    let Some(direction) = direction.filter(|d| *d == "asc" || *d == "desc") else {
        return Ok(Value::Null);
    };
    Ok(match ITEM_SORT_KEYS.iter().find(|k| Some(**k) == column) {
        Some(key) => json!({ "key": key, "direction": direction }),
        None => Value::Null,
    })
}

/// `onStep`: whether a row survives the step-id facet, when one is set.
fn on_step(row: &Js<'_>, filter: &Js<'_>) -> Result<bool, String> {
    let step = raw_facet(filter, STEP_ID_FACET)?;
    Ok(step.is_undefined() || step.is_str("") || row.get("stepId")?.strict_eq(&step))
}

/// `fromJob`: whether a row survives the job facet, when one is set.
fn from_job(row: &Js<'_>, filter: &Js<'_>) -> Result<bool, String> {
    let job = raw_facet(filter, JOB_ID_FACET)?;
    if job.is_undefined() || job.is_str("") {
        return Ok(true);
    }
    let origin = row.get("origin")?;
    Ok(!origin.is_nullish() && origin.get("jobId")?.strict_eq(&job))
}

/// Port of `matchesArchiveFilter` (`packages/core/src/viewFilters.ts:314`).
pub fn matches_archive_filter(item: Value, filter: Value) -> Result<bool, String> {
    let (item, filter) = (Js::of(&item), Js::of(&filter));
    Ok(on_step(&item, &filter)? && from_job(&item, &filter)?)
}

/// Port of `matchesBoardQuery` (`packages/core/src/viewFilters.ts:337`).
pub fn matches_board_query(card: Value, filter: Value) -> Result<bool, String> {
    let (card, filter) = (Js::of(&card), Js::of(&filter));
    if !on_step(&card, &filter)? || !from_job(&card, &filter)? {
        return Ok(false);
    }
    let needle = needle(&filter)?;
    if needle.is_empty() {
        return Ok(true);
    }
    for (field, name) in [("title", "card.title"), ("key", "card.key")] {
        if lower_includes(
            &string_for(&card.get(field)?, name, "toLowerCase")?,
            &needle,
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Port of `showsAgentList` (`packages/core/src/viewFilters.ts:362`).
pub fn shows_agent_list(filter: Value) -> Result<bool, String> {
    let tab = raw_facet(&Js::of(&filter), "tab")?;
    Ok(tab.is_undefined() || tab.is_str("agents"))
}

/// Port of `matchesAgentFilter` (`packages/core/src/viewFilters.ts:385`).
pub fn matches_agent_filter(agent: Value, filter: Value) -> Result<bool, String> {
    let (agent, filter) = (Js::of(&agent), Js::of(&filter));
    let facets = filter.get("facets")?;
    if !agent.get("archivedAt")?.is_null() && !facets.get("archived")?.is_str("true") {
        return Ok(false);
    }

    let role = facets.get("role")?;
    if !role.is_undefined() && !role.is_str(ANY) && !agent.get("role")?.strict_eq(&role) {
        return Ok(false);
    }

    let status = facets.get("status")?;
    if !status.is_undefined() && !status.is_str(ANY) {
        let enabled = Js::owned(Value::Bool(status.is_str("enabled")));
        if !(agent.get("archivedAt")?.is_null() && enabled.strict_eq(&agent.get("enabled")?)) {
            return Ok(false);
        }
    }

    let needle = needle(&filter)?;
    let shown = |name: &str| -> Result<String, String> { Ok(agent.get(name)?.to_js_string()) };
    let text = format!(
        "{} {} {}",
        shown("name")?,
        shown("role")?,
        shown("provider")?
    );
    Ok(needle.is_empty() || lower_includes(&text, &needle))
}

/// Port of `orderAgents` (`packages/core/src/viewFilters.ts:405`).
pub fn order_agents(agents: Value) -> Result<Value, String> {
    let agents = Js::of(&agents);
    let live = agents.filter("agents", |agent| Ok(agent.get("archivedAt")?.is_null()))?;
    let retired = agents.filter("agents", |agent| Ok(!agent.get("archivedAt")?.is_null()))?;
    Ok(Value::Array(
        live.into_iter().chain(retired).cloned().collect(),
    ))
}

/// Port of `matchesInboxFilter` (`packages/core/src/viewFilters.ts:439`).
pub fn matches_inbox_filter(item: Value, filter: Value) -> Result<bool, String> {
    let (item, filter) = (Js::of(&item), Js::of(&filter));
    let category = raw_facet(&filter, "category")?;
    let blocking = || -> Result<bool, String> { Ok(item.get("blocking")?.truthy()) };
    let in_category = if category.is_nullish() || category.is_str("all") {
        true
    } else if category.is_str("blocking") {
        blocking()?
    } else if category.is_str("mentions") {
        !blocking()? && !item.get("kind")?.is_str("note")
    } else if category.is_str("fyi") {
        !blocking()? && item.get("kind")?.is_str("note")
    } else if category.is_str("unassigned") {
        item.get("waitingOn")?.get("who")?.is_str("unclaimed")
    } else {
        true
    };
    if !in_category {
        return Ok(false);
    }

    let needle = needle(&filter)?;
    if needle.is_empty() {
        return Ok(true);
    }
    let shown = |name: &str| -> Result<String, String> { Ok(item.get(name)?.to_js_string()) };
    let text = format!(
        "{} {} {}",
        shown("itemKey")?,
        shown("itemTitle")?,
        shown("body")?
    );
    Ok(lower_includes(&text, &needle))
}

/// `[...items]` for the values JSON holds: arrays by element, strings by code point.
fn spread(items: &Js<'_>) -> Result<Vec<Value>, String> {
    match items.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(units) => Ok(char::decode_utf16(units.iter().copied())
            .map(|c| match c {
                Ok(c) => Value::String(c.to_string()),
                Err(e) => json!({ "$utf16": [e.unpaired_surrogate()] }),
            })
            .collect()),
        _ => Err("TypeError: items is not iterable".into()),
    }
}

/// Port of `orderInbox` (`packages/core/src/viewFilters.ts:463`).
pub fn order_inbox(items: Value) -> Result<Value, String> {
    // `sort` moves `undefined` to the end without ever handing it to the comparator.
    let (mut items, undefined): (Vec<Value>, Vec<Value>) =
        spread(&Js::of(&items))?.into_iter().partition(|v| !Js::of(v).is_undefined());
    eo_js::sort(&mut items, |a, b| {
        let later = Js::of(b).get("createdAt")?.to_number();
        Ok(later - Js::of(a).get("createdAt")?.to_number())
    })?;
    items.extend(undefined);
    Ok(Value::Array(items))
}

/* ── `localeCompare`, copied from rust/context-rs ─────────────────────── */

/// Accented letters and the base and combining mark they decompose to (NFD), per mark.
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
/// Whitespace, then punctuation and ASCII symbols, in CLDR root order.
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
/// The combining marks whose secondary order is not their code point order.
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

/// The first code point of each run of ten decimal digits outside ASCII: Arabic-Indic, the
/// Indic scripts, Thai, Lao, Tibetan, Myanmar, Khmer, Mongolian, fullwidth and the
/// mathematical digits.
const DIGIT_ZEROS: [u32; 26] = [
    0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xDE6,
    0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0xFF10, 0x1D7CE, 0x1D7D8, 0x1D7E2,
    0x1D7EC, 0x1D7F6,
];

/// What the root collation sorts a compatibility variant as, a tertiary difference apart:
/// other scripts' digits, superscript, subscript and circled digits, the long s and the Latin
/// digraph letters.
fn variant(c: char) -> Option<String> {
    let cp = u32::from(c);
    let digit = |d: u32| char::from_digit(d, 10).map(String::from);
    if let Some(zero) = DIGIT_ZEROS.iter().find(|&&z| (z..z + 10).contains(&cp)) {
        return digit(cp - zero);
    }
    match cp {
        0xB9 => digit(1),
        0xB2 | 0xB3 => digit(cp - 0xB0),
        0x2070 | 0x2074..=0x2079 | 0x2080..=0x2089 => digit(cp & 0xF),
        0x2460..=0x2468 => digit(cp - 0x245F),
        0x2160..=0x217F => {
            const ROMAN: [&str; 16] = [
                "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "l", "c",
                "d", "m",
            ];
            ROMAN.get(usize::try_from(cp & 0xF).ok()?).map(|r| (*r).to_owned())
        }
        0x17F => Some("s".into()),
        0x1C4..=0x1C6 => Some("dz\u{30C}".into()),
        0x1C7..=0x1C9 => Some("lj".into()),
        0x1CA..=0x1CC => Some("nj".into()),
        0x1F1..=0x1F3 => Some("dz".into()),
        _ => None,
    }
}

/// The collation elements of one character, as `[primary, secondary, tertiary]`.
fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return; // ignorable: controls and format characters, the byte order mark among them
    }
    if let Some(bases) = variant(c) {
        let start = out.len();
        bases.chars().for_each(|b| weights(b, out));
        for w in out[start..].iter_mut().filter(|w| w[0] != 0) {
            w[2] = COMMON + 3;
        }
        return;
    }
    if (0x300..=0x36F).contains(&cp) {
        let rank = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + i as u32);
        out.push([0, rank, COMMON]);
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
    } else if c == 'ı' {
        0x30_0000 + (u32::from('i') - u32::from('a')) * 2 + 1 // dotless i: between i and j
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + i as u32
    } else if c == '$' {
        0x1F_0000 // currency: after the other symbols
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x50_0000 + kana, // after the other scripts, before Han
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if (0x3400..=0x9FFF).contains(&cp) || (0x2_0000..=0x3_FFFF).contains(&cp) {
        0x60_0000 + cp // Han: last of the letters
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp // other symbols, emoji among them: after punctuation, before digits
    };
    out.push([primary, COMMON, tertiary]);
}

/// `a.localeCompare(b)` in V8's default locale: an approximation of the ICU root collation
/// (non-ignorable punctuation; letters by base, then accents, then case) for the scripts EO's
/// comment ids and kinds are written in — Latin, Greek, kana, Han, digits, ASCII punctuation
/// and emoji.
fn collate(a: &str, b: &str) -> f64 {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return match a.cmp(b) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        }; // digits, then letters, with nothing at the lower levels: byte order is the order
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
        match order {
            std::cmp::Ordering::Less => return -1.0,
            std::cmp::Ordering::Greater => return 1.0,
            std::cmp::Ordering::Equal => {}
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(text: &str, facets: Value) -> Value {
        json!({ "text": text, "facets": facets })
    }

    #[test]
    fn keys_compare_by_number_within_a_prefix() {
        assert!(compare_keys("EO-9".into(), "EO-10".into()).unwrap() < 0.0);
        assert!(compare_keys("API-3".into(), "EO-1".into()).unwrap() < 0.0);
        assert_eq!(key_parts("a\n1"), None);
    }

    #[test]
    fn item_filter_reads_facets_then_text() {
        let item = json!({ "type": "story", "parentId": null, "key": "EO-1", "title": "Fix it", "git": { "branch": null }, "stepId": null });
        assert!(
            matches_item_filter(
                item.clone(),
                filter(" fix ", json!({ "parent": "__none__" }))
            )
            .unwrap()
        );
        assert!(!matches_item_filter(item.clone(), filter("", json!({ "type": "bug" }))).unwrap());
        assert!(!matches_item_filter(item, filter("", json!({ "step": "Review" }))).unwrap());
        assert!(is_empty_item_filter(filter(" ", json!({ "attention": "false" }))).unwrap());
    }

    #[test]
    fn agents_and_inbox_order() {
        let agents = json!([{ "archivedAt": 1, "n": 1 }, { "archivedAt": null, "n": 2 }]);
        assert_eq!(order_agents(agents).unwrap()[0]["n"], 2);
        let inbox = json!([{ "createdAt": 1 }, { "createdAt": 3 }, { "createdAt": 2 }]);
        assert_eq!(
            order_inbox(inbox).unwrap(),
            json!([{ "createdAt": 3 }, { "createdAt": 2 }, { "createdAt": 1 }])
        );
        assert!(order_inbox(json!(null)).is_err());
        let holes = json!([eo_js::undefined_value(), { "createdAt": 1 }]);
        assert_eq!(order_inbox(holes).unwrap()[1], eo_js::undefined_value());
    }

    #[test]
    fn sorts_parse_back() {
        let sort = json!("title:desc");
        assert_eq!(
            parse_item_sort(sort).unwrap(),
            json!({ "key": "title", "direction": "desc" })
        );
        assert_eq!(parse_item_sort(json!("size:asc")).unwrap(), Value::Null);
    }
}
