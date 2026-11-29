//! The Rust port of `packages/engine/src/archive.ts`: which items have been finished long
//! enough to leave the project (KAN-33).
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `Map` and `Set` keys compare as
//! JS compares them (SameValueZero, objects by identity), and `Map` keeps insertion order.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// A `Map`/`Set` key under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(Vec<u16>),
    Ref(usize),
}

fn key(value: &Js<'_>) -> Key {
    match value.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) => Key::Num(if n.is_nan() { f64::NAN } else { n + 0.0 }.to_bits()),
        Kind::String(units) => Key::Str(units),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(value.json().map_or(0, |v| std::ptr::from_ref(v).addr()))
        }
    }
}

/// `candidate.item[field]` as a key.
fn item_key(candidate: &Js<'_>, field: &str) -> Result<Key, String> {
    let item = candidate.get("item")?;
    Ok(key(&item.get(field)?))
}

/// `for (const each of value)`: arrays by element, strings by code point.
fn iterate<'v>(value: &'v Js<'_>, name: &str) -> Result<Vec<Js<'v>>, String> {
    match value.kind() {
        Kind::Array(items) => Ok(items.iter().map(Js::of).collect()),
        Kind::String(units) => Ok(char::decode_utf16(units)
            .map(|c| Js::owned(Value::String(c.map_or('\u{FFFD}', |c| c).to_string())))
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// `Math.max(a, b)`: NaN wins, and `+0` beats `-0`.
fn math_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

/// Port of `archivableItems` (`packages/engine/src/archive.ts:64`).
pub fn archivable_items(input: Value) -> Result<Vec<Value>, String> {
    let input = Js::of(&input);
    let candidates = input.destructure("candidates")?;
    let delay_ms = input.destructure("delayMs")?.to_number();
    let now = input.destructure("now")?.to_number();
    let candidates = iterate(&candidates, "candidates")?;

    let long_enough =
        |terminal_since: Option<f64>| terminal_since.is_some_and(|at| now - at >= delay_ms);

    // An item on none is a feature: it is finished when the work it owns is.
    let mut children_of: HashMap<Key, Vec<&Js<'_>>> = HashMap::new();
    for candidate in &candidates {
        let parent_id = item_key(candidate, "parentId")?;
        if parent_id == Key::Null {
            continue;
        }
        children_of.entry(parent_id).or_default().push(candidate);
    }

    let is_done = |candidate: &Js<'_>| -> Result<bool, String> {
        let terminal_since = candidate.destructure("terminalSince")?;
        let finished = candidate.destructure("finished")?;
        if item_key(candidate, "stepId")? != Key::Null {
            let since = (!terminal_since.is_null()).then(|| terminal_since.to_number());
            return Ok(finished.truthy() && long_enough(since));
        }
        // No stories means no evidence it is done.
        let children = children_of
            .get(&item_key(candidate, "id")?)
            .map_or(&[][..], Vec::as_slice);
        if children.is_empty() {
            return Ok(false);
        }
        for child in children {
            if item_key(child, "stepId")? == Key::Null || !child.get("finished")?.truthy() {
                return Ok(false);
            }
        }
        let mut last = Some(0.0);
        for child in children {
            let at = child.get("terminalSince")?;
            last = match last {
                Some(latest) if !at.is_null() => Some(math_max(latest, at.to_number())),
                _ => None,
            };
        }
        Ok(long_enough(last))
    };

    let mut eligible: Vec<&Js<'_>> = Vec::new();
    let mut eligible_at: HashMap<Key, usize> = HashMap::new();
    for candidate in &candidates {
        if is_done(candidate)? {
            let id = item_key(candidate, "id")?;
            match eligible_at.get(&id) {
                Some(&at) => eligible[at] = candidate,
                None => {
                    eligible_at.insert(id, eligible.len());
                    eligible.push(candidate);
                }
            }
        }
    }

    // A parent waits for its whole subtree, checked against every candidate.
    let mut live_child_parents: HashSet<Key> = HashSet::new();
    for candidate in &candidates {
        let parent_id = item_key(candidate, "parentId")?;
        if parent_id != Key::Null && !eligible_at.contains_key(&item_key(candidate, "id")?) {
            live_child_parents.insert(parent_id);
        }
    }

    let mut out = Vec::new();
    for candidate in eligible {
        if !live_child_parents.contains(&item_key(candidate, "id")?) {
            out.push(candidate.get("item")?.to_value());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(id: &str, parent: Option<&str>, step: Option<&str>, since: Value, done: bool) -> Value {
        let item = json!({ "id": id, "parentId": parent, "stepId": step });
        json!({ "item": item, "terminalSince": since, "finished": done })
    }

    fn run(candidates: Value, delay: i64, now: i64) -> Result<Vec<String>, String> {
        let out =
            archivable_items(json!({ "candidates": candidates, "delayMs": delay, "now": now }))?;
        Ok(out.iter().map(|item| item["id"].to_string()).collect())
    }

    #[test]
    fn finished_long_enough_archives() {
        let a = cand("a", None, Some("done"), json!(0), true);
        let b = cand("b", None, Some("done"), json!(90), true);
        let c = cand("c", None, Some("done"), Value::Null, true);
        let d = cand("d", None, Some("todo"), json!(0), false);
        assert_eq!(run(json!([a, b, c, d]), 50, 100).unwrap(), vec!["\"a\""]);
    }

    #[test]
    fn a_feature_waits_for_its_stories() {
        let done = cand("s1", Some("f"), Some("done"), json!(10), true);
        let live = cand("s2", Some("f"), Some("todo"), Value::Null, false);
        let feature = cand("f", None, None, Value::Null, false);
        assert_eq!(
            run(json!([feature, done]), 0, 20).unwrap(),
            vec!["\"f\"", "\"s1\""]
        );
        assert_eq!(
            run(json!([feature, done, live]), 0, 20).unwrap(),
            vec!["\"s1\""]
        );
        assert!(run(json!([feature]), 0, 20).unwrap().is_empty());
    }

    #[test]
    fn same_value_zero_keys() {
        let k = |v: Value| key(&Js::owned(v));
        assert_eq!(k(json!({ "$num": "-0" })), k(json!(0)));
        assert_eq!(k(json!({ "$num": "NaN" })), k(json!({ "$num": "NaN" })));
        let (x, y) = (json!({}), json!({}));
        assert_ne!(key(&Js::of(&x)), key(&Js::of(&y)));
        assert_eq!(math_max(-0.0, 0.0).to_bits(), 0.0_f64.to_bits());
    }

    #[test]
    fn malformed_inputs_throw() {
        assert!(archivable_items(Value::Null).is_err());
        assert!(run(json!(3), 0, 0).is_err());
        assert!(run(json!([{ "item": null }]), 0, 0).is_err());
        assert!(run(json!(""), 0, 0).unwrap().is_empty());
    }
}
