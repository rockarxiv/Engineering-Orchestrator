//! `memory/duplicates.ts` (EO-480, EO-611): which agent-written entries repeat one another, word
//! for word or nearly, found without a model call — the consolidator's folds and likely-duplicate
//! marks, and the entries `memory_note`'s answer names as close to a note.
//!
//! An entry is a `MemoryEntryView` as JSON. Similarity is the full-text index's own measure: the
//! Dice coefficient of the bodies' trigrams, case folded as `eo_fold_case` folds them
//! (`db/textFold.ts`) and whitespace runs made one space (`db/approximateSearch.ts`).
//!
//! Held to the TypeScript by `apps/shell/tests/ported/memory_duplicates.rs`, replaying
//! `ported-memory-duplicates.json`.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

/// `NEAR_DUPLICATE_SIMILARITY`.
pub const NEAR_DUPLICATE_SIMILARITY: f64 = 0.45;
/// `CONSOLIDATION_BATCH_LIMITS`: the most entries, and characters, one batch holds.
pub const BATCH_MAX_ENTRIES: usize = 30;
pub const BATCH_MAX_CHARS: usize = 15_000;

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn by_person(entry: &Value) -> bool {
    entry["source"]["type"] == "person"
}

/// What a word keeps of its punctuation (`plainWord`): trailing sentence marks off, then one
/// backtick each side; a word that would be left empty is kept whole.
fn plain_word(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    let (mut start, mut end) = (0, chars.len());
    while end > start && matches!(chars[end - 1], '.' | ',' | ';' | ':' | '\u{2026}') {
        end -= 1;
    }
    if end > start && chars[end - 1] == '`' {
        end -= 1;
    }
    if end > start && chars[start] == '`' {
        start += 1;
    }
    if start == end {
        word.to_owned()
    } else {
        chars[start..end].iter().collect()
    }
}

/// `normalisedBody(body)`: case folded, split on whitespace, each word's punctuation trimmed.
pub fn normalised_body(body: &str) -> String {
    crate::ported::store::fold_case(body)
        .split(crate::ported::is_js_space)
        .filter(|word| !word.is_empty())
        .map(plain_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Newest first, then the greater id first (`newestFirst`).
fn newest_first(a: &Value, b: &Value) -> std::cmp::Ordering {
    let (x, y) = (
        a["createdAt"].as_f64().unwrap_or(0.0),
        b["createdAt"].as_f64().unwrap_or(0.0),
    );
    y.partial_cmp(&x)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| text(b, "id").cmp(&text(a, "id")))
}

/// `exactDuplicates(entries)`: each set of agent-written entries that say the same, the newest
/// kept (`{ kept, retired }`). A person's entry is never one, and an entry kept although it
/// contradicts a repository file is only ever the same as another such.
pub fn exact_duplicates(entries: &[Value]) -> Vec<Value> {
    let mut sets: Vec<(String, Vec<Value>)> = Vec::new();
    for entry in entries {
        if by_person(entry) {
            continue;
        }
        let key = format!(
            "{}:{}",
            if entry["contradictsRepositoryFile"] == json!(true) {
                "1"
            } else {
                "0"
            },
            normalised_body(&text(entry, "body"))
        );
        match sets.iter_mut().find(|(at, _)| *at == key) {
            Some((_, set)) => set.push(entry.clone()),
            None => sets.push((key, vec![entry.clone()])),
        }
    }
    sets.into_iter()
        .filter(|(_, set)| set.len() > 1)
        .map(|(_, mut set)| {
            set.sort_by(newest_first);
            let kept = set.remove(0);
            json!({ "kept": kept, "retired": set })
        })
        .collect()
}

/// `exactDuplicateOperations(sets)`: each repeat retired, naming the entry kept.
pub fn exact_duplicate_operations(sets: &[Value]) -> Value {
    let retire: Vec<Value> = sets
        .iter()
        .flat_map(|set| {
            let kept = text(&set["kept"], "id");
            set["retired"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |entry| {
                    json!({ "id": entry["id"], "reason": format!("repeats {kept} word for word") })
                })
        })
        .collect();
    json!({ "retire": retire, "merge": [], "rewrite": [] })
}

/// A body's trigrams as the full-text index holds them (`indexTrigrams`).
pub fn index_trigrams(body: &str) -> HashSet<String> {
    let spaced = crate::ported::store::fold_case(body)
        .split(crate::ported::is_js_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let chars: Vec<char> = spaced.chars().collect();
    chars
        .windows(3)
        .map(|piece| piece.iter().collect())
        .collect()
}

fn similarity_of(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.iter().filter(|piece| b.contains(*piece)).count();
    #[expect(clippy::cast_precision_loss, reason = "counts of trigrams")]
    let similarity = (2 * shared) as f64 / (a.len() + b.len()) as f64;
    similarity
}

/// `duplicateSimilarity(a, b)`.
pub fn duplicate_similarity(a: &str, b: &str) -> f64 {
    similarity_of(&index_trigrams(a), &index_trigrams(b))
}

/// `closestEntries(body, entries)` (EO-611): the entries above `NEAR_DUPLICATE_SIMILARITY`,
/// closest first.
pub fn closest_entries(body: &str, entries: &[Value]) -> Vec<Value> {
    let mine = index_trigrams(body);
    let mut scored: Vec<(f64, Value)> = entries
        .iter()
        .map(|entry| {
            (
                similarity_of(&mine, &index_trigrams(&text(entry, "body"))),
                entry.clone(),
            )
        })
        .filter(|(similarity, _)| *similarity > NEAR_DUPLICATE_SIMILARITY)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(_, entry)| entry).collect()
}

/// `nearDuplicateGroups(entries, neighbours, limits)`: agent-written entries whose bodies are
/// close, by the pairs the full-text index's neighbours name, joined likeliest pair first while
/// the joined group fits a batch; each group oldest entry first. `neighbours` is the
/// `EntryNeighbours` map (`None`: the index could not be asked, and nothing is grouped).
pub fn near_duplicate_groups(
    entries: &[Value],
    neighbours: Option<&HashMap<String, Vec<String>>>,
    max_entries: usize,
    max_chars: usize,
) -> Vec<Vec<Value>> {
    let Some(neighbours) = neighbours else {
        return Vec::new();
    };
    let agents: Vec<&Value> = entries.iter().filter(|entry| !by_person(entry)).collect();
    let by_id: HashMap<String, &Value> = agents
        .iter()
        .map(|entry| (text(entry, "id"), *entry))
        .collect();
    let mut pieces: HashMap<String, HashSet<String>> = HashMap::new();
    let mut pairs: Vec<(String, String, f64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in &agents {
        let id = text(entry, "id");
        for other_id in neighbours.get(&id).map(Vec::as_slice).unwrap_or_default() {
            let Some(other) = by_id.get(other_id) else {
                continue;
            };
            if *other_id == id {
                continue;
            }
            let (a, b) = if id < *other_id {
                (id.clone(), other_id.clone())
            } else {
                (other_id.clone(), id.clone())
            };
            if !seen.insert(format!("{a}|{b}")) {
                continue;
            }
            let mine = pieces
                .entry(id.clone())
                .or_insert_with(|| index_trigrams(&text(entry, "body")))
                .clone();
            let theirs = pieces
                .entry(other_id.clone())
                .or_insert_with(|| index_trigrams(&text(other, "body")));
            let similarity = similarity_of(&mine, theirs);
            if similarity > NEAR_DUPLICATE_SIMILARITY {
                pairs.push((a, b, similarity));
            }
        }
    }
    pairs.sort_by(|x, y| {
        y.2.partial_cmp(&x.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| x.0.cmp(&y.0))
            .then_with(|| x.1.cmp(&y.1))
    });
    // Groups by id, each a list of ids under a number; joined pair by pair while they fit.
    let mut group_of: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<String>> = Vec::new();
    let body_chars = |id: &String| crate::core::memory::js::length(&text(by_id[id], "body"));
    for (a, b, _) in &pairs {
        let left = group_of.get(a).copied();
        let right = group_of.get(b).copied();
        if left.is_some() && left == right {
            continue;
        }
        let left_ids = left.map_or_else(|| vec![a.clone()], |at| groups[at].clone());
        let right_ids = right.map_or_else(|| vec![b.clone()], |at| groups[at].clone());
        let joined: Vec<String> = left_ids.into_iter().chain(right_ids).collect();
        if joined.len() > max_entries || joined.iter().map(body_chars).sum::<usize>() > max_chars {
            continue;
        }
        groups.push(joined.clone());
        let at = groups.len() - 1;
        for id in &joined {
            group_of.insert(id.clone(), at);
        }
    }
    let mut listed: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for (a, _, _) in &pairs {
        let Some(at) = group_of.get(a).copied() else {
            continue;
        };
        if !listed.insert(at) {
            continue;
        }
        let mut group: Vec<Value> = groups[at].iter().map(|id| by_id[id].clone()).collect();
        group.sort_by(|x, y| {
            let (p, q) = (
                x["createdAt"].as_f64().unwrap_or(0.0),
                y["createdAt"].as_f64().unwrap_or(0.0),
            );
            p.partial_cmp(&q)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    if text(x, "id") < text(y, "id") {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    }
                })
        });
        out.push(group);
    }
    out
}

/// `likelyDuplicatesOf(groups)`: each entry of a group, with the others of its group, as a `Map`
/// marker in the order set.
pub fn likely_duplicates_of(groups: &[Vec<Value>]) -> Value {
    let mut marks: Vec<(Value, Value)> = Vec::new();
    for group in groups {
        for entry in group {
            let others: Vec<Value> = group
                .iter()
                .filter(|other| other["id"] != entry["id"])
                .map(|other| other["id"].clone())
                .collect();
            match marks.iter_mut().find(|(id, _)| *id == entry["id"]) {
                Some((_, held)) => *held = Value::Array(others),
                None => marks.push((entry["id"].clone(), Value::Array(others))),
            }
        }
    }
    json!({ "$map": marks.into_iter().map(|(id, others)| json!([id, others])).collect::<Vec<_>>() })
}
