//! `supervisor/dispatchBlockers.ts`: why an item is not going to be dispatched, in the words EO
//! says it in (EO-135, EO-347, EO-776, EO-912), and the refusals a rerun, a mention and a
//! dispatch meet.
//!
//! Every function of the file is already a gated port (`desktop-supervisor-rs`, CORE.md rule 6):
//! one mapping from each reason to a condition and a fix, so that a refusal, a resume's outlook
//! and a hold's note cannot come to say different things about one condition (invariant 8). This
//! is the core's door to them, each throw the TypeScript's.
//!
//! The reasons are the engine's (`DispatchBlocker`: `paused`, `unknown_step`,
//! `step_not_dispatchable`, `open_dependency`, `touches_overlap`, `awaiting_input`, `held`,
//! `run_active`, `retry_backoff`, `watching`, `watch_held`, `route_limit`, `no_agent`,
//! `agent_unavailable`), the pack's gate's (`no_acceptance_criteria`,
//! `dependency_pull_request_pending`), the project's (`project_archived`), and a request's
//! (`agent_disabled`, `agent_archived`, `step_moved`, `step_reassigned`, `mention_depth`).

use desktop_supervisor_rs::port;
use serde_json::Value;

use crate::core::memory::js::thrown;
use crate::core::store::Outcome;

/// `gateRefusalLine(refusal)`: a gate's refusal as one line on the item's card.
pub fn gate_refusal_line(refusal: &Value) -> Outcome<Value> {
    port::gate_refusal_line(refusal.clone()).map_err(thrown)
}

/// `touchesHoldLine(blocker)`: the overlap hold as one line (EO-912).
pub fn touches_hold_line(blocker: &Value) -> Outcome<String> {
    port::touches_hold_line(blocker.clone()).map_err(thrown)
}

/// `gateWords(blocker)`: what a `reached` edge that still holds waits for; none for `finished`.
pub fn gate_words(blocker: &Value) -> Outcome<Option<String>> {
    port::gate_words(blocker.clone()).map_err(thrown)
}

/// `blockerWords(blocker)`: `{ condition, fix }`, or `undefined` for a reason with no words.
pub fn blocker_words(blocker: &Value) -> Outcome<Value> {
    port::blocker_words(blocker.clone())
        .map(|words| words.0)
        .map_err(thrown)
}

/// `unrunnableStepNote(stepName, blocker)`: a step nothing will run (`no_agent`,
/// `agent_unavailable`).
pub fn unrunnable_step_note(step_name: &str, blocker: &Value) -> Outcome<String> {
    port::unrunnable_step_note(step_name.to_owned(), blocker.clone()).map_err(thrown)
}

/// `rerunRefusal(step, blocker)`: a rerun turned down, and why.
pub fn rerun_refusal(step: &Value, blocker: &Value) -> Outcome<String> {
    port::rerun_refusal(step.clone(), blocker.clone()).map_err(thrown)
}

/// `pullRequestHoldNote(stepName, blocker)`.
pub fn pull_request_hold_note(step_name: &str, blocker: &Value) -> Outcome<String> {
    port::pull_request_hold_note(step_name.to_owned(), blocker.clone()).map_err(thrown)
}

/// `touchesHoldNote(stepName, blocker)`.
pub fn touches_hold_note(step_name: &str, blocker: &Value) -> Outcome<String> {
    port::touches_hold_note(step_name.to_owned(), blocker.clone()).map_err(thrown)
}

/// `archivedAgentRefusal(blocker, did)`.
pub fn archived_agent_refusal(blocker: &Value, did: &str) -> Outcome<String> {
    port::archived_agent_refusal(blocker.clone(), did.to_owned()).map_err(thrown)
}

/// `outOfProjectMentionRefusal(words)`.
pub fn out_of_project_mention_refusal(words: &Value) -> Outcome<String> {
    port::out_of_project_mention_refusal(words.clone()).map_err(thrown)
}

/// `outOfProjectDispatchRefusal(words)`.
pub fn out_of_project_dispatch_refusal(words: &Value) -> Outcome<String> {
    port::out_of_project_dispatch_refusal(words.clone()).map_err(thrown)
}

/// `outOfProjectRecoveryNote(words, what, role)`.
pub fn out_of_project_recovery_note(words: &Value, what: &str, role: &str) -> Outcome<String> {
    port::out_of_project_recovery_note(words.clone(), what.to_owned(), role.to_owned())
        .map_err(thrown)
}

/// `mentionDepthRefusal(blocker)`: the agent-to-agent chain ran long enough (EO-212).
pub fn mention_depth_refusal(blocker: &Value) -> Outcome<String> {
    port::mention_depth_refusal(blocker.clone()).map_err(thrown)
}

/// `resumeOutlook(stepName, blocker)`: what a resume may promise, given what still holds.
pub fn resume_outlook(step_name: &str, blocker: &Value) -> Outcome<String> {
    port::resume_outlook(step_name.to_owned(), blocker.clone()).map_err(thrown)
}

/// `stoppedByHandNote(stepName, rerunWith)` (EO-175).
pub fn stopped_by_hand_note(step_name: &str, rerun_with: &Value) -> Outcome<String> {
    port::stopped_by_hand_note(step_name.to_owned(), rerun_with.clone()).map_err(thrown)
}
