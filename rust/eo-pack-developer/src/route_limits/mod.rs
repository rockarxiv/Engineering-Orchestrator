//! The developer pack's paragraphs for the comment a route's traversal limit holds an item with
//! (`routeLimitNotes.ts`, EO-921, rust/W8.md P5): the pack's half of `routeLimit.notes`. Which
//! go into the comment, and what is warned of, is the core's (`route_limit_note_lines`, R3).

use eo_core::core::store::Store;
use serde_json::{Value, json};

use crate::answering::read;
use crate::wiring::unchanged::{ReviewVerdict, review_verdicts_of_runs};

/// `REVIEW_ACTION`.
const REVIEW_ACTION: &str = "review";

/// `Number#toString()` for the counts a verdict records.
fn count(value: f64) -> String {
    eo_js::Js::of(&json!(value)).to_js_string()
}

/// `roundWords(round)`: one round, as the line reads it.
fn round_words(round: Option<&ReviewVerdict>) -> String {
    let Some(round) = round else {
        return "not recorded".to_owned();
    };
    if round.declared_criteria == 0.0 {
        return "none declared".to_owned();
    }
    if round.verdict == "approve" {
        return format!(
            "{} of {}",
            count(round.declared_criteria),
            count(round.declared_criteria)
        );
    }
    if round.verdict != "reject" {
        return "not judged".to_owned();
    }
    format!("{} of {}", count(round.met), count(round.declared_criteria))
}

/// `reviewRoundsNote(db, item, overrun)`: for a route out of a step that reviews, the criteria each
/// counted review round found met, out of those declared; null otherwise, or where no round
/// recorded a verdict.
pub fn review_rounds_note(store: &Store, overrun: &Value) -> Result<Value, String> {
    if overrun
        .get("fromStep")
        .and_then(|step| step.get("entryAction"))
        .and_then(Value::as_str)
        != Some(REVIEW_ACTION)
    {
        return Ok(Value::Null);
    }
    let traversals = overrun["traversals"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let run_ids: Vec<&str> = traversals
        .iter()
        .filter_map(|traversal| traversal["runId"].as_str())
        .collect();
    let verdicts = read(store, |connection| {
        review_verdicts_of_runs(connection, &run_ids)
    })?;
    let rounds: Vec<Option<&ReviewVerdict>> = traversals
        .iter()
        .map(|traversal| {
            traversal["runId"].as_str().and_then(|run_id| {
                verdicts
                    .iter()
                    .find(|(id, _)| id == run_id)
                    .map(|(_, verdict)| verdict)
            })
        })
        .collect();
    if rounds.iter().all(Option::is_none) {
        return Ok(Value::Null);
    }
    Ok(json!(format!(
        "Acceptance criteria met in each of these {} review rounds, oldest first: {}.",
        rounds.len(),
        rounds
            .iter()
            .map(|round| round_words(*round))
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// `routeLimitNoteAnswers(developerRouteLimitNotes, db, item, overrun)`: each of the pack's
/// paragraphs as it said it — a string, `null`, or `{ failed }` with what it threw.
pub fn notes(store: &Store, args: &Value) -> Value {
    let overrun = args.get("overrun").unwrap_or(&Value::Null);
    let answer = match review_rounds_note(store, overrun) {
        Ok(note) => note,
        Err(failed) => json!({ "failed": failed }),
    };
    json!([answer])
}
