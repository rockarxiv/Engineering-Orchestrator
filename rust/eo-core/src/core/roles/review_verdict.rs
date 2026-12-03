//! The reviewer's verdict, put into the thread (`roles/reviewVerdict.ts`): its feedback, its
//! blocking issues and, on a rejection, how much of the item's acceptance criteria the review
//! examined (EO-200) — a verdict that left criteria unexamined says so rather than passing for a
//! complete list (invariant 5); the verdict's run event; and, on an approval, the census of
//! rejections against the baseline from before coverage shipped.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, comments, run_events};

use super::reads::{REVIEW_VERDICT_EVENT, list_review_verdicts_by_item, spec_shape_of_type};
use super::{agent_author, field, number, template, text, thrown};

/// `PRE_CHANGE_BASELINE` (`@eo/engine`'s `reviewCoverage.ts`): the census before coverage shipped.
// recorded-literal: the constant PRE_CHANGE_BASELINE from @eo/engine
mod baseline {
    pub const REJECTIONS: f64 = 136.0;
    pub const SINGLE_ISSUE: f64 = 99.0;
    pub const SINGLE_ISSUE_SHARE: f64 = 99.0 / 136.0;
    pub const ISSUES_PER_REJECTION: f64 = 1.4;
    pub const MAX_ROUNDS: f64 = 13.0;
    pub const PREVIOUSLY_QUOTED: f64 = 0.83;
}

/// A numeric field of a summary or census, as JavaScript holds it.
fn count(value: &Value, key: &str) -> f64 {
    field(value, key)
        .and_then(Value::as_f64)
        .unwrap_or(f64::NAN)
}

/// `STATE_LABELS[state]`.
fn state_label(state: Option<&str>) -> &'static str {
    match state {
        Some("met") => "met",
        Some("not_met") => "**NOT MET**",
        Some("not_assessed") => "**not assessed**",
        Some("not_reported") => "**not reported** — the review said nothing about this criterion",
        _ => "undefined",
    }
}

/// `renderCoverage(summary)`: the coverage under the feedback, or nothing where the item declares
/// no criteria and the review reported on none.
fn render_coverage(summary: &Value) -> String {
    let entries = field(summary, "entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let extra = field(summary, "extra")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let declared = count(summary, "declared");
    if declared == 0.0 && extra.is_empty() {
        return String::new();
    }
    let line = |entry: &Value| {
        let note = match field(entry, "note") {
            Some(note) if crate::ported::js::truthy(note) => {
                format!("\n  {}", template(Some(note)))
            }
            _ => String::new(),
        };
        format!(
            "- {} — {}{note}",
            template(field(entry, "criterion")),
            state_label(text(entry, "state"))
        )
    };
    let unexamined = count(summary, "unexamined");
    let settled = declared - unexamined;
    let headline = if declared == 0.0 {
        "This ticket declares no acceptance criteria; the reviewer reported on the following anyway.".to_owned()
    } else if crate::ported::js::truthy(field(summary, "complete").unwrap_or(&Value::Null)) {
        format!(
            "**Acceptance-criteria coverage: all {} examined.**",
            number(declared)
        )
    } else {
        format!(
            "**Acceptance-criteria coverage: {} of {} examined — {} left unexamined, so this review does not establish that the blocking issues it lists are all of them.**",
            number(settled),
            number(declared),
            number(unexamined)
        )
    };
    let mut sections = vec![headline];
    if !entries.is_empty() {
        sections.push(String::new());
        sections.extend(entries.iter().map(line));
    }
    if !extra.is_empty() {
        sections.push(String::new());
        sections.push("Reported, but matching no criterion this ticket declares:".to_owned());
        sections.extend(extra.iter().map(line));
    }
    format!("\n\n{}", sections.join("\n"))
}

/// `postReviewFeedback(db, item, agentId, runId, review)`: the verdict as an approval or a
/// rejection, its run event, and an approval's census. `review` is the answer as
/// `ReviewOutputSchema` parsed it.
pub fn post_review_feedback(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    review: &Value,
) -> Outcome<()> {
    let verdict = text(review, "verdict");
    let rejected = verdict == Some("reject");
    let blocking: Vec<Value> = if rejected {
        field(review, "blocking_issues")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let issues = if rejected {
        format!(
            "\n\n**Blocking issues:**\n{}",
            blocking
                .iter()
                .map(|issue| format!("- {}", template(Some(issue))))
                .collect::<Vec<_>>()
                .join("\n")
        )
    } else {
        String::new()
    };
    let approved = verdict == Some("approve");
    // `acceptanceCriteriaOf(item, getItemType(db, item.typeId)?.specShape)`.
    let shape = spec_shape_of_type(store, field(item, "typeId"))?
        .unwrap_or_else(|| json!({ "$undefined": true }));
    let declared: Vec<String> =
        match core_domain_rs::port::acceptance_criteria_of(item.clone(), shape).map_err(thrown)? {
            Value::Array(criteria) => criteria
                .iter()
                .map(|criterion| template(Some(criterion)))
                .collect(),
            _ => Vec::new(),
        };
    let declared_count = declared.len();
    let coverage = if rejected {
        Some(
            reviewcoverage_rs::port::summarise_criteria_coverage(
                declared,
                field(review, "criteria_coverage")
                    .cloned()
                    .unwrap_or(Value::Null),
            )
            .map_err(thrown)?,
        )
    } else {
        None
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": field(item, "id").cloned().unwrap_or(Value::Null),
            "runId": run_id,
            "author": agent_author(agent_id),
            "kind": if approved { "approval" } else { "rejection" },
            "body": format!(
                "{}\n\n{}{issues}{}",
                if approved { "Approved." } else { "Changes requested." },
                template(field(review, "feedback")),
                coverage.as_ref().map(render_coverage).unwrap_or_default()
            ),
        }),
    )?;
    record_verdict(
        store,
        run_id,
        verdict,
        blocking.len(),
        declared_count,
        coverage.as_ref(),
    )?;
    if approved {
        report_census(store, item)?;
    }
    Ok(())
}

/// `recordVerdict(db, runId, review, declaredCriteria, coverage)`: the verdict's
/// `review_verdict` event, which the census is computed from.
fn record_verdict(
    store: &Store,
    run_id: &str,
    verdict: Option<&str>,
    blocking_issues: usize,
    declared_criteria: usize,
    coverage: Option<&Value>,
) -> Outcome<()> {
    let of = |key: &str| {
        coverage
            .and_then(|coverage| field(coverage, key))
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| json!(0))
    };
    let payload = json!({
        "verdict": verdict,
        "blockingIssues": blocking_issues,
        "declaredCriteria": declared_criteria,
        "met": of("met"),
        "notMet": of("notMet"),
        "notAssessed": of("notAssessed"),
        "notReported": of("notReported"),
        "unexamined": of("unexamined"),
    });
    run_events::append_run_event(store, run_id, &json!(REVIEW_VERDICT_EVENT), &payload)
}

/// `percent(share)`.
fn percent(share: Option<f64>) -> String {
    match share {
        None => "n/a".to_owned(),
        Some(share) => format!("{}%", number(crate::ported::js::math_round(share * 100.0))),
    }
}

/// A share or ratio of the census, `null` where it has none.
fn share(census: &Value, key: &str) -> Option<f64> {
    field(census, key).and_then(Value::as_f64)
}

/// `x.toFixed(2)`: the nearest multiple of 0.01, the larger on an exact tie (copied from
/// `core-policy-rs`, as rust/RULES.md asks).
fn to_fixed_2(x: f64) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number(x);
    }
    // `(-0).toFixed(2)` is "0.00": only a value below zero is signed.
    let sign = if x < 0.0 { "-" } else { "" };
    let exact = format!("{:.60}", x.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = exact.get(point + 3..).unwrap_or("");
    let rounded = if tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') {
        // An exact tie, which Rust rounds to even: take the larger.
        let mut digits: Vec<u8> = exact[..point + 3]
            .bytes()
            .filter(u8::is_ascii_digit)
            .collect();
        let mut index = digits.len();
        loop {
            if index == 0 {
                digits.insert(0, b'1');
                break;
            }
            index -= 1;
            if digits[index] == b'9' {
                digits[index] = b'0';
            } else {
                digits[index] += 1;
                break;
            }
        }
        let digits = String::from_utf8_lossy(&digits).into_owned();
        let (whole, fraction) = digits.split_at(digits.len() - 2);
        format!("{whole}.{fraction}")
    } else {
        format!("{:.2}", x.abs())
    };
    format!("{sign}{rounded}")
}

/// `reportCensus(db, item)`: the rounds this ticket took and the rejections since coverage
/// shipped against the baseline, as EO's note.
fn report_census(store: &Store, item: &Value) -> Outcome<()> {
    let by_item = list_review_verdicts_by_item(store)?;
    let census = reviewcoverage_rs::port::review_census(by_item.clone()).map_err(thrown)?;
    let here = by_item
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| super::same(field(entry, "item"), field(item, "key")))
        })
        .and_then(|entry| {
            field(entry, "reviews")
                .and_then(Value::as_array)
                .map(Vec::len)
        })
        .unwrap_or(0);
    let fixed = |key: &str| share(&census, key).map_or_else(|| "n/a".to_owned(), to_fixed_2);
    let comparison = if count(&census, "rejections") == 0.0 {
        format!(
            "No rejection has been recorded since acceptance-criteria coverage shipped, so there is nothing yet to set against the {} baseline.",
            percent(Some(baseline::SINGLE_ISSUE_SHARE))
        )
    } else {
        [
            format!(
                "**{}** of rejections since acceptance-criteria coverage shipped carried exactly one blocking issue ({} of {}), against a **{}** baseline before it ({} of {}).",
                percent(share(&census, "singleIssueShare")),
                number(count(&census, "singleIssue")),
                number(count(&census, "rejections")),
                percent(Some(baseline::SINGLE_ISSUE_SHARE)),
                number(baseline::SINGLE_ISSUE),
                number(baseline::REJECTIONS)
            ),
            format!(
                "Issues per rejection: {}, against {}.",
                fixed("issuesPerRejection"),
                to_fixed_2(baseline::ISSUES_PER_REJECTION)
            ),
            format!(
                "Rounds per ticket: {} over {}, worst {}, against a worst of {}.",
                fixed("roundsPerItem"),
                number(count(&census, "items")),
                number(count(&census, "maxRounds")),
                number(baseline::MAX_ROUNDS)
            ),
            if count(&census, "rejectionsWithCriteria") == 0.0 {
                "No rejection yet has been against a ticket declaring acceptance criteria, so coverage has nothing to report.".to_owned()
            } else {
                format!(
                    "{} of rejections examined every criterion ({} of {}).",
                    percent(share(&census, "fullCoverageShare")),
                    number(count(&census, "fullCoverage")),
                    number(count(&census, "rejectionsWithCriteria"))
                )
            },
        ]
        .join("\n\n")
    };
    let body = format!(
        "**Review census.** This ticket took {here} review round{}.\n\n{comparison}\n\n\
         Recompute any of this with `pnpm dlx tsx scripts/review-census.mts`, which reads the same `run_events` rows \
         and can replay the pre-change reviews the baseline is taken over. The {} \
         that `reviewer.md` used to quote came from a census nothing could repeat, and did not survive being recomputed.",
        if here == 1 { "" } else { "s" },
        percent(Some(baseline::PREVIOUSLY_QUOTED))
    );
    comments::post_comment(
        store,
        &json!({
            "itemId": field(item, "id").cloned().unwrap_or(Value::Null),
            "author": { "type": "engine" },
            "kind": "note",
            "body": body,
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::to_fixed_2;

    #[test]
    fn to_fixed_takes_the_larger_on_an_exact_tie_as_javascript_does() {
        assert_eq!(to_fixed_2(1.125), "1.13");
        assert_eq!(to_fixed_2(1.4), "1.40");
        assert_eq!(to_fixed_2(2.0 / 3.0), "0.67");
        assert_eq!(to_fixed_2(0.0), "0.00");
        assert_eq!(to_fixed_2(1.005), "1.00");
    }
}
