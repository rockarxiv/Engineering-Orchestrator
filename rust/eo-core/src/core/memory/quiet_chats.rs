//! A conversation's learning reviews, once it has gone quiet (`memory/quietChats.ts`): which of
//! its threads are owed a review of their newest run, and when.

use serde_json::{Value, json};

use crate::core::store::Outcome;
use crate::core::unported::Deps;

use super::js::{get, items, js_number, less, number, set_has, text};

/// `quietChatReview(input)`, its `reviewFor` callback asked through `deps` (`reviewFor`, with
/// the run).
pub fn quiet_chat_review(deps: Deps<'_>, input: &Value) -> Outcome<Value> {
    let runs = items(get(input, "runs"));
    let reviewed_through = get(input, "reviewedThrough").filter(|through| !through.is_null());
    let skipped = get(input, "skipped");
    // Each thread's newest run, the map ordered by it: (threadId, review).
    let mut threads: Vec<(Value, Value)> = Vec::new();
    for run in runs {
        if let Some(through) = reviewed_through
            && !less(
                through.as_str().unwrap_or_default(),
                text(run, "id").unwrap_or_default(),
            )
        {
            continue;
        }
        let thread_id = get(run, "threadId")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value);
        if thread_id.is_null() || set_has(skipped, get(run, "id").unwrap_or(&Value::Null)) {
            continue;
        }
        let review = deps.ask("reviewFor", vec![run.clone()])?;
        if review.is_null() {
            continue;
        }
        let earlier = threads
            .iter()
            .position(|(held, _)| *held == thread_id)
            .map(|at| threads.remove(at).1);
        let full = earlier
            .as_ref()
            .is_some_and(|earlier| text(earlier, "review") == Some("full"));
        let mut run_ids: Vec<Value> = earlier
            .as_ref()
            .map(|earlier| items(get(earlier, "runIds")).to_vec())
            .unwrap_or_default();
        run_ids.push(get(run, "id").cloned().unwrap_or(Value::Null));
        let mut thread = json!({
            "runId": get(run, "id").cloned().unwrap_or(Value::Null),
            "review": if full { json!("full") } else { review },
            "runIds": run_ids,
        });
        if !crate::core::unported::is_undefined(&thread_id) {
            thread["threadId"] = thread_id.clone();
        }
        threads.push((thread_id, thread));
    }
    if threads.is_empty() {
        return Ok(json!({ "kind": "settled" }));
    }
    if runs
        .iter()
        .any(|run| matches!(text(run, "status"), Some("queued" | "running")))
    {
        return Ok(json!({ "kind": "waiting", "dueAt": null }));
    }
    let last = runs.iter().fold(0.0_f64, |max, run| {
        let at = ["endedAt", "startedAt"]
            .iter()
            .find_map(|key| get(run, key).filter(|at| !at.is_null()))
            .map_or(0.0, |at| eo_js::Js::of(at).to_number());
        if at.is_nan() || max.is_nan() {
            f64::NAN
        } else {
            max.max(at)
        }
    });
    let due_at = last + number(input, "idleMs");
    if number(input, "now") < due_at {
        return Ok(json!({ "kind": "waiting", "dueAt": js_number(due_at) }));
    }
    Ok(
        json!({ "kind": "due", "threads": threads.into_iter().map(|(_, thread)| thread).collect::<Vec<_>>() }),
    )
}
