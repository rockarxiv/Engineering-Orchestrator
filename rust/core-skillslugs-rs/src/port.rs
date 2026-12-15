//! The Rust port of `packages/core/src/skillSlugs.ts`: deciding what a batch of skills is
//! called (EO-105). The pure half of slug allocation: given some skills and the slugs already
//! spoken for, it decides what each one is called, the same way every time.
//!
//! `normalize("NFKD")` runs on ICU4X's data (`icu_normalizer`), the same ICU data V8 uses.
//! Everything after the accent strip is ASCII, so the slices below are byte slices.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use icu_normalizer::DecomposingNormalizerBorrowed;
use serde_json::Value;
use std::collections::HashSet;

// recorded-literal: the constant SKILL_SLUG_MAX_LENGTH from @eo/core
const SKILL_SLUG_MAX_LENGTH: usize = 64;
// recorded-literal: the constant FALLBACK_SKILL_SLUG from @eo/core
const FALLBACK_SKILL_SLUG: &str = "skill";

/// `value.replace(/^-+/, "").replace(/-+$/, "")`.
fn trim_hyphens(value: &str) -> &str {
    value.trim_matches('-')
}

/// `value.slice(0, end)` on a string known to be ASCII.
fn ascii_prefix(value: &str, end: usize) -> &str {
    &value[..end.min(value.len())]
}

/// `/[^a-z0-9]+/g` replaced with `-`: one run, one hyphen.
fn collapse(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_run = false;
    for c in value.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    out
}

fn slugify(name: &str) -> String {
    let decomposed = DecomposingNormalizerBorrowed::new_nfkd().normalize(name);
    let without_accents: String = decomposed
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect();
    let collapsed = collapse(&without_accents.to_lowercase());
    let truncated = trim_hyphens(ascii_prefix(
        trim_hyphens(&collapsed),
        SKILL_SLUG_MAX_LENGTH,
    ));
    if truncated.is_empty() {
        FALLBACK_SKILL_SLUG
    } else {
        truncated
    }
    .to_owned()
}

/// Port of `slugifySkillName` (`packages/core/src/skillSlugs.ts:73`).
pub fn slugify_skill_name(name: String) -> Result<String, String> {
    Ok(slugify(&name))
}

/// `value.normalize(...)` and `value.trim()`: only strings have them.
fn string_for(value: &Js<'_>, path: &str, method: &str) -> Result<String, String> {
    match value.kind() {
        Kind::String(u) => Ok(String::from_utf16_lossy(&u)),
        Kind::Undefined | Kind::Null => Err(format!(
            "TypeError: Cannot read properties of {} (reading '{method}')",
            value.to_js_string()
        )),
        _ => Err(format!("TypeError: {path}.{method} is not a function")),
    }
}

/// `new Set(taken)`: `undefined` and `null` are empty, a string is its code points, an array
/// its elements; anything else is not iterable.
fn set_of(taken: &Js<'_>) -> Result<HashSet<String>, String> {
    let not_iterable = |what: String| {
        Err(format!(
            "TypeError: {what} is not iterable (cannot read property Symbol(Symbol.iterator))"
        ))
    };
    match taken.kind() {
        Kind::Undefined | Kind::Null => Ok(HashSet::new()),
        Kind::String(u) => Ok(char::decode_utf16(u)
            .map(|c| c.map_or_else(|_| "\u{FFFD}".to_owned(), String::from))
            .collect()),
        Kind::Array(items) => Ok(items.iter().filter_map(|v| Js::of(v).as_string()).collect()),
        // A `Set` or `Map` crosses as `{"$set": [..]}` / `{"$map": [[k, v], ..]}`. Iterating a
        // Set yields its elements; a Map yields `[k, v]` pairs, which are never strings.
        Kind::Object(o) if o.len() == 1 && o.contains_key("$set") => Ok(o["$set"]
            .as_array()
            .map(|items| items.iter().filter_map(|v| Js::of(v).as_string()).collect())
            .unwrap_or_default()),
        Kind::Object(o) if o.len() == 1 && o.contains_key("$map") => Ok(HashSet::new()),
        Kind::Object(_) => not_iterable("object".into()),
        Kind::Bool(_) => not_iterable(format!("boolean {}", taken.to_js_string())),
        Kind::Number(_) => not_iterable(format!("number {}", taken.to_js_string())),
    }
}

/// Port of `allocateSkillSlugs` (`packages/core/src/skillSlugs.ts:108`): names a batch of
/// skills, in order, avoiding each other and `taken`. First come, first served.
pub fn allocate_skill_slugs(requests: Value, taken: Option<Value>) -> Result<Vec<String>, String> {
    let taken = Js::opt(taken.as_ref());
    let mut used = set_of(&taken)?;
    let requests = Js::of(&requests);
    let mut out = Vec::new();
    for request in requests.array_for("map", "requests")? {
        let request = Js::of(request);
        let slug = request.get("slug")?;
        let wanted = if slug.is_nullish()
            || string_for(&slug, "request.slug", "trim")?
                .trim_matches(is_js_whitespace)
                .is_empty()
        {
            slugify(&string_for(
                &request.get("name")?,
                "request.name",
                "normalize",
            )?)
        } else {
            slugify(&string_for(&slug, "request.slug", "normalize")?)
        };
        out.push(claim(wanted, &mut used));
    }
    Ok(out)
}

/// Takes `wanted` if it is free, or the first numbered variant that is. The stem is
/// re-truncated for every suffix so the result still fits.
fn claim(wanted: String, used: &mut HashSet<String>) -> String {
    if used.insert(wanted.clone()) {
        return wanted;
    }
    for attempt in 2usize.. {
        let suffix = format!("-{attempt}");
        let stem = trim_hyphens(ascii_prefix(
            &wanted,
            SKILL_SLUG_MAX_LENGTH.saturating_sub(suffix.len()),
        ));
        let stem = if stem.is_empty() {
            FALLBACK_SKILL_SLUG
        } else {
            stem
        };
        let candidate = format!("{stem}{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    // INFALLIBLE: every attempt yields a new candidate and `used` is finite.
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slugifies_accents_and_runs() {
        assert_eq!(slugify("Résumé review"), "resume-review");
        assert_eq!(slugify("PR  --  review"), "pr-review");
        assert_eq!(slugify("🎉"), "skill");
        assert_eq!(slugify("ﬁle"), "file");
        assert_eq!(slugify(&"a".repeat(70)).len(), 64);
    }

    #[test]
    fn numbers_collisions_and_reads_taken() {
        let requests = json!([{ "name": "PR review" }, { "name": "x", "slug": "pr review" }, { "name": "!!!", "slug": " " }]);
        let got = allocate_skill_slugs(requests, Some(json!("s")));
        assert_eq!(
            got,
            Ok(vec![
                "pr-review".into(),
                "pr-review-2".into(),
                "skill".into()
            ])
        );
        let long = "b".repeat(64);
        let got = allocate_skill_slugs(json!([{ "name": long }]), Some(json!([long])));
        assert_eq!(got.map(|v| v[0].len()), Ok(64));
        assert!(allocate_skill_slugs(json!([]), Some(json!(true))).is_err());
        assert!(allocate_skill_slugs(json!([{ "name": 1 }]), None).is_err());
    }
}
