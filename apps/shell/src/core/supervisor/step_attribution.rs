//! `supervisor/stepAttribution.ts`: which step a comment was written at, the newest word from
//! each step an item has passed through, and what a person has said since an agent last looked.
//!
//! A comment written during a run belongs to that run's step; everything else is placed by where
//! the transition history says the item sat at that moment, ties going to the old step. The two
//! pure halves `desktop-supervisor-rs` already ports (`humanCommentsSince`, `lastRunOf`) are used
//! from there (CORE.md rule 6).

use desktop_supervisor_rs::port;
use serde_json::{Value, json};

use super::asked::{JsMap, field, lt, num};
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::store::Outcome;

/// What `createStepAttribution` returns: the item's history, oldest first, and the runs its
/// comments may have been written during.
pub struct StepAttribution {
    original: Value,
    history: Vec<Value>,
    runs_by_id: JsMap,
}

/// `transition` happened before `comment` was written: ties on the millisecond broken by id, so
/// that a person's note explaining a move belongs to the step it was moved from.
fn precedes(transition: &Value, comment: &Value) -> bool {
    let (ts, created_at) = (num(transition, "ts"), num(comment, "createdAt"));
    if ts != created_at {
        return ts < created_at;
    }
    lt(&field(transition, "id"), &field(comment, "id"))
}

/// `createStepAttribution(item, transitions, runs)`.
pub fn create_step_attribution(
    item: &Value,
    transitions: &[Value],
    runs: &[Value],
) -> Outcome<StepAttribution> {
    let mut runs_by_id = JsMap::new();
    for run in runs {
        runs_by_id.set(field(run, "id"), run.clone());
    }
    let mut history = transitions.to_vec();
    eo_js::sort(&mut history, |a, b| {
        let by_time = num(a, "ts") - num(b, "ts");
        if by_time != 0.0 && !by_time.is_nan() {
            return Ok(by_time);
        }
        Ok(if lt(&field(a, "id"), &field(b, "id")) {
            -1.0
        } else {
            1.0
        })
    })
    .map_err(thrown)?;
    let original = match history.first() {
        None => field(item, "stepId"),
        Some(first) => field(first, "fromStepId"),
    };
    Ok(StepAttribution {
        original,
        history,
        runs_by_id,
    })
}

impl StepAttribution {
    /// `stepOf(comment)`: the step id, or `null` where the comment predates any step.
    pub fn step_of(&self, comment: &Value) -> Value {
        let run = match get(comment, "runId") {
            None | Some(Value::Null) => None,
            Some(run_id) => self.runs_by_id.get(run_id),
        };
        if let Some(run) = run {
            let step = field(run, "stepId");
            if eo_js::Js::of(&step).truthy() && !eo_js::Js::of(&field(run, "dryRun")).truthy() {
                return step;
            }
        }
        let mut step = self.original.clone();
        for transition in &self.history {
            if !precedes(transition, comment) {
                break;
            }
            step = field(transition, "toStepId");
        }
        step
    }
}

/// `held` is absent, or older than `candidate`.
fn newer(held: Option<&Value>, candidate: &Value) -> bool {
    let Some(held) = held else {
        return true;
    };
    let (at, candidate_at) = (num(held, "createdAt"), num(candidate, "createdAt"));
    at < candidate_at || (at == candidate_at && lt(&field(held, "id"), &field(candidate, "id")))
}

/// `latestCommentPerStep(comments, attribution)`: `{ stepId, comment }` for the newest word from
/// each step, in the order the surviving comments were written. A person's comment is never one;
/// a plain engine note stands in only where the step said nothing else.
pub fn latest_comment_per_step(
    comments: &[Value],
    attribution: &StepAttribution,
) -> Outcome<Vec<Value>> {
    let mut spoken = JsMap::new();
    let mut heard = JsMap::new();
    for comment in comments {
        if text(comment, "authorType") == Some("human") {
            continue;
        }
        let step_id = attribution.step_of(comment);
        if step_id.is_null() {
            continue;
        }
        let blocking = matches!(text(comment, "kind"), Some("rejection" | "escalation"));
        let into = if text(comment, "authorType") == Some("engine") && !blocking {
            &mut heard
        } else {
            &mut spoken
        };
        if newer(into.get(&step_id), comment) {
            into.set(step_id, comment.clone());
        }
    }
    for (step_id, note) in heard.iter() {
        if !spoken.has(step_id) {
            spoken.set(step_id.clone(), note.clone());
        }
    }
    let mut out: Vec<Value> = spoken
        .iter()
        .map(|(step_id, comment)| json!({ "stepId": step_id, "comment": comment }))
        .collect();
    eo_js::sort(&mut out, |a, b| {
        let by_time = num(&a["comment"], "createdAt") - num(&b["comment"], "createdAt");
        if by_time != 0.0 && !by_time.is_nan() {
            return Ok(by_time);
        }
        Ok(
            if lt(&field(&a["comment"], "id"), &field(&b["comment"], "id")) {
                -1.0
            } else {
                1.0
            },
        )
    })
    .map_err(thrown)?;
    Ok(out)
}

/// `humanCommentsSince(comments, priorRun)`: what a person has said since the agent's last run
/// here ended — everything, when it has never run.
pub fn human_comments_since(comments: &[Value], prior_run: Option<&Value>) -> Outcome<Vec<Value>> {
    let since = port::human_comments_since(
        Value::Array(comments.to_vec()),
        prior_run.cloned().unwrap_or_else(eo_js::undefined_value),
    )
    .map_err(thrown)?;
    Ok(items(Some(&since)).to_vec())
}

/// `lastRunOf(runs, agentId)`: the agent's newest finished run with a thread, if any.
pub fn last_run_of(runs: &[Value], agent_id: &Value) -> Outcome<Option<Value>> {
    let last = port::last_run_of(Value::Array(runs.to_vec()), agent_id.clone()).map_err(thrown)?;
    Ok(super::asked::found(last))
}

/// Every comment's step, as the recording asks it.
pub fn steps_of(attribution: &StepAttribution, comments: &[Value]) -> Vec<Value> {
    comments
        .iter()
        .map(|comment| attribution.step_of(comment))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::asked::same;
    use super::*;

    #[test]
    fn a_tie_with_a_move_goes_to_the_step_it_left() {
        let item = json!({ "stepId": "b" });
        let moves = [json!({ "id": "t1", "ts": 10, "fromStepId": "a", "toStepId": "b" })];
        let attribution = create_step_attribution(&item, &moves, &[]).expect("attribution");
        let note = json!({ "id": "t0", "createdAt": 10, "runId": null });
        let later = json!({ "id": "t2", "createdAt": 10, "runId": null });
        assert_eq!(attribution.step_of(&note), json!("a"));
        assert_eq!(attribution.step_of(&later), json!("b"));
        assert!(same(&attribution.original, &json!("a")));
    }
}
