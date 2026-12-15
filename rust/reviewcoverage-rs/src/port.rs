//! The Rust port of `packages/engine/src/reviewCoverage.ts`: a review's acceptance-criteria
//! coverage, and the census over many of them (EO-200).
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt, is_js_whitespace, number_value, sort};
use serde_json::{Value, json};

/// Compared loosely on purpose: case, runs of whitespace and trailing punctuation aside.
fn normalise(text: &str) -> String {
    let lower = text.to_lowercase();
    // `.replace(/\s+/g, " ")`
    let mut collapsed = String::with_capacity(lower.len());
    let mut in_space = false;
    for c in lower.chars() {
        if is_js_whitespace(c) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(c);
            in_space = false;
        }
    }
    // Trimmed before the trailing punctuation is stripped, not after.
    collapsed
        .trim_matches(is_js_whitespace)
        .trim_end_matches(['.', ',', ';', ':'])
        .trim_matches(is_js_whitespace)
        .to_string()
}

/// `normalise(value)` for a value the types promised was a string.
fn normalise_value(value: &Js<'_>, name: &str) -> Result<String, String> {
    match value.as_string() {
        Some(text) => Ok(normalise(&text)),
        None => {
            value.get("toLowerCase")?;
            Err(format!("TypeError: {name}.toLowerCase is not a function"))
        }
    }
}

/// `{ criterion, state, note: entry.note ?? null }`.
fn coverage_entry(criterion: Value, state: &Js<'_>, note: &Js<'_>) -> Value {
    let note = if note.is_nullish() {
        Value::Null
    } else {
        note.to_value()
    };
    json!({ "criterion": criterion, "state": state.to_value(), "note": note })
}

/// Port of `summariseCriteriaCoverage` (`packages/engine/src/reviewCoverage.ts:99`).
pub fn summarise_criteria_coverage(
    criteria: Vec<String>,
    coverage: Value,
) -> Result<Value, String> {
    let declared: Vec<&String> = criteria
        .iter()
        .filter(|criterion| !criterion.trim_matches(is_js_whitespace).is_empty())
        .collect();
    let coverage = Js::of(&coverage);
    let mut unclaimed: Vec<(&Value, bool)> = coverage
        .array_for("map", "coverage")?
        .iter()
        .map(|entry| (entry, false))
        .collect();

    let mut entries = Vec::with_capacity(declared.len());
    for criterion in &declared {
        let key = normalise(criterion);
        let mut matched = None;
        for (i, (entry, taken)) in unclaimed.iter().enumerate() {
            if *taken {
                continue;
            }
            let echoed = Js::of(entry);
            if normalise_value(&echoed.get("criterion")?, "candidate.entry.criterion")? == key {
                matched = Some(i);
                break;
            }
        }
        let criterion = Value::String((*criterion).clone());
        entries.push(match matched {
            None => coverage_entry(criterion, &Js::owned(json!("not_reported")), &Js::UNDEFINED),
            Some(i) => {
                unclaimed[i].1 = true;
                let entry = Js::of(unclaimed[i].0);
                coverage_entry(criterion, &entry.get("result")?, &entry.get("note")?)
            }
        });
    }

    let mut extra = Vec::new();
    for (entry, _) in unclaimed.iter().filter(|(_, taken)| !taken) {
        let entry = Js::of(entry);
        let criterion = entry.get("criterion")?.to_value();
        extra.push(coverage_entry(
            criterion,
            &entry.get("result")?,
            &entry.get("note")?,
        ));
    }

    let count = |state: &str| {
        entries
            .iter()
            .filter(|e| Js::of(&e["state"]).is_str(state))
            .count()
    };
    let not_assessed = count("not_assessed");
    let not_reported = count("not_reported");
    let (met, not_met) = (count("met"), count("not_met"));
    Ok(json!({
        "entries": entries,
        "extra": extra,
        "declared": declared.len(),
        "met": met,
        "notMet": not_met,
        "notAssessed": not_assessed,
        "notReported": not_reported,
        "unexamined": not_assessed + not_reported,
        "complete": not_assessed + not_reported == 0,
    }))
}

/// `whole === 0 ? null : part / whole`.
fn share(part: f64, whole: usize) -> Value {
    if whole == 0 {
        Value::Null
    } else {
        number_value(part / whole as f64)
    }
}

/// JS `a + b`: concatenation once either side is (or becomes) a string, else addition.
fn js_add(a: &Js<'_>, b: &Js<'_>) -> Value {
    let stringy =
        |v: &Js<'_>| matches!(v.kind(), Kind::String(_) | Kind::Array(_) | Kind::Object(_));
    if stringy(a) || stringy(b) {
        Value::String(a.to_js_string() + &b.to_js_string())
    } else {
        number_value(a.to_number() + b.to_number())
    }
}

/// SameValueZero, the equality `Map` keys use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// `reviews.filter((review) => review.verdict === verdict)`.
fn with_verdict<'v>(reviews: &'v [Value], verdict: &str) -> Result<Vec<&'v Value>, String> {
    let mut kept = Vec::new();
    for review in reviews {
        if Js::of(review).get("verdict")?.is_str(verdict) {
            kept.push(review);
        }
    }
    Ok(kept)
}

/// Port of `reviewCensus` (`packages/engine/src/reviewCoverage.ts:212`).
pub fn review_census(by_item: Value) -> Result<Value, String> {
    let by_item = Js::of(&by_item);
    let items = by_item.array_for("flatMap", "byItem")?;
    let mut reviews = Vec::new();
    for entry in items {
        let entry = Js::of(entry);
        match entry.get("reviews")?.kind() {
            Kind::Array(list) => reviews.extend(list.iter().cloned()),
            _ => reviews.push(entry.get("reviews")?.to_value()),
        }
    }
    let rejections = with_verdict(&reviews, "reject")?;
    let mut sizes: Vec<(Value, f64)> = Vec::new();
    for rejection in &rejections {
        let rejection = Js::of(rejection);
        let issues = rejection.get("blockingIssues")?;
        match sizes
            .iter_mut()
            .find(|(k, _)| same_value_zero(&Js::of(k), &issues))
        {
            Some((_, count)) => *count += 1.0,
            None => sizes.push((issues.to_value(), 1.0)),
        }
    }

    let zero = Js::owned(json!(0));
    let mut with_criteria = Vec::new();
    for rejection in &rejections {
        if gt(&Js::of(rejection).get("declaredCriteria")?, &zero) {
            with_criteria.push(*rejection);
        }
    }
    let mut full = 0;
    for rejection in &with_criteria {
        full += usize::from(Js::of(rejection).get("unexamined")?.strict_eq(&zero));
    }
    let mut rounds = Vec::with_capacity(items.len());
    for entry in items {
        let entry = Js::of(entry);
        rounds.push(entry.get("reviews")?.get("length")?.to_number());
    }

    let one = Js::owned(json!(1));
    let single = sizes
        .iter()
        .find(|(k, _)| same_value_zero(&Js::of(k), &one))
        .map_or(0.0, |(_, count)| *count);
    let mut total = json!(0);
    for rejection in &rejections {
        total = js_add(&Js::of(&total), &Js::of(rejection).get("blockingIssues")?);
    }
    sort(&mut sizes, |a, b| {
        Ok(Js::of(&a.0).to_number() - Js::of(&b.0).to_number())
    })?;
    let histogram: Vec<Value> = sizes
        .into_iter()
        .map(|(issues, count)| json!({ "issues": issues, "rejections": number_value(count) }))
        .collect();
    // `Math.max(...rounds)`: NaN once any round count is not a number.
    let max_rounds = rounds.iter().fold(f64::NEG_INFINITY, |max, &n| {
        if max.is_nan() || n.is_nan() {
            f64::NAN
        } else {
            max.max(n)
        }
    });

    Ok(json!({
        "items": items.len(),
        "reviews": reviews.len(),
        "approvals": with_verdict(&reviews, "approve")?.len(),
        "rejections": rejections.len(),
        "needsInput": with_verdict(&reviews, "needs_user_input")?.len(),
        "singleIssue": number_value(single),
        "singleIssueShare": share(single, rejections.len()),
        "issuesPerRejection": share(Js::of(&total).to_number(), rejections.len()),
        "issueHistogram": histogram,
        "roundsPerItem": share(reviews.len() as f64, items.len()),
        "maxRounds": if rounds.is_empty() { json!(0) } else { number_value(max_rounds) },
        "rejectionsWithCriteria": with_criteria.len(),
        "fullCoverage": full,
        "fullCoverageShare": share(full as f64, with_criteria.len()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoes_match_loosely_and_once() {
        let out = summarise_criteria_coverage(
            vec!["429 over budget".into(), "Per key".into(), "  ".into()],
            json!([
                { "criterion": "429  OVER budget.  ", "result": "met" },
                { "criterion": "429 over budget", "result": "not_met", "note": "dup" },
            ]),
        )
        .unwrap();
        assert_eq!(out["declared"], json!(2));
        assert_eq!(out["entries"][0]["state"], json!("met"));
        assert_eq!(out["entries"][1]["state"], json!("not_reported"));
        assert_eq!(out["extra"][0]["note"], json!("dup"));
        assert_eq!(out["unexamined"], json!(1));
        assert_eq!(out["complete"], json!(false));
        assert!(summarise_criteria_coverage(vec!["a".into()], json!([null])).is_err());
    }

    #[test]
    fn census_counts_rejections_by_size() {
        let review = |verdict: &str, issues: i64, unexamined: i64| json!({ "verdict": verdict, "blockingIssues": issues, "declaredCriteria": 2, "unexamined": unexamined });
        let out = review_census(json!([
            { "item": "a", "reviews": [review("reject", 2, 0), review("reject", 1, 1)] },
            { "item": "b", "reviews": [review("approve", 0, 0)] },
        ]))
        .unwrap();
        assert_eq!(out["rejections"], json!(2));
        assert_eq!(out["singleIssueShare"], json!(0.5));
        assert_eq!(out["issuesPerRejection"], json!(1.5));
        assert_eq!(
            out["issueHistogram"][0],
            json!({ "issues": 1, "rejections": 1 })
        );
        assert_eq!(out["maxRounds"], json!(2));
        assert_eq!(out["fullCoverageShare"], json!(0.5));
        assert!(review_census(json!({})).is_err());
    }
}
