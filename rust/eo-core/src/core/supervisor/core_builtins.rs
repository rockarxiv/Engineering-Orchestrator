//! `coreBuiltins.ts`: the functions the core runs itself (EO-459) — today one, `wait_until`,
//! which waits until a moment in time read from the step's `at` input or the item's field its
//! `field` input names (`waitUntilMoment`, the gated port's). Before the moment the answer is
//! `waiting`; at it or after, `reached`; a moment that cannot be read is `failed`, with a note.

use serde_json::{Value, json};

use super::builtins::{BuiltinContext, BuiltinOutcome};
use crate::core::memory::js::iso_string;
use crate::core::store::{Outcome, Thrown, comments};

/// The core function that waits (`WAIT_UNTIL_ACTION`).
pub const WAIT_UNTIL_ACTION: &str = "wait_until";
/// What a check that is still waiting answers (`WAITING_RESULT`).
pub const WAITING_RESULT: &str = "waiting";

/// `createWaitUntil(now)`'s runner, run at `now` (the core's clock, as `Date.now` was).
pub fn wait_until(context: &BuiltinContext<'_>, now: f64) -> Outcome<BuiltinOutcome> {
    let inputs = context.inputs.cloned().unwrap_or_else(|| json!({}));
    let spec = context.item.get("spec").cloned();
    let moment = core_registry_core_rs::port::wait_until_moment(inputs, spec).map_err(Thrown)?;
    if moment.get("ok") != Some(&Value::Bool(true)) {
        let reason = moment
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        // The run's row first: a check has none until it has something to record.
        if let Some(ensure_run) = context.ensure_run {
            ensure_run()?;
        }
        comments::post_comment(
            context.deps.store,
            &json!({
                "itemId": context.item.get("id").cloned().unwrap_or(Value::Null),
                "runId": context.run_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!("\"{WAIT_UNTIL_ACTION}\" could not tell when to stop waiting. {reason}"),
                // The body quotes whatever the input or the field held: an at-name in it stays text.
                "parseBodyMentions": false,
            }),
        )?;
        return Ok(json!({ "ok": true, "result": "failed", "detail": reason }));
    }
    let at = moment.get("at").and_then(Value::as_f64).unwrap_or(f64::NAN);
    let source = moment
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let when = iso_string(at);
    if now < at {
        return Ok(json!({
            "ok": true,
            "result": WAITING_RESULT,
            "detail": format!("Waiting until {when}, from {source}."),
        }));
    }
    Ok(
        json!({ "ok": true, "result": "reached", "detail": format!("{when}, from {source}, has come.") }),
    )
}

/// `createCoreBuiltinRunners(now)`: each core function by its action.
pub fn core_builtin_actions() -> [&'static str; 1] {
    [WAIT_UNTIL_ACTION]
}

/// Runs the core function named `action`, or `None` for one the core does not have.
pub fn run_core_builtin(
    action: &str,
    context: &BuiltinContext<'_>,
    now: f64,
) -> Option<Outcome<BuiltinOutcome>> {
    (action == WAIT_UNTIL_ACTION).then(|| wait_until(context, now))
}
