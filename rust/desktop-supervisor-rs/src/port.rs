//! The Rust port of `apps/desktop/src/main/supervisor/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `attemptLimitStop` (`apps/desktop/src/main/supervisor/attemptLimit.ts:11`).
pub fn attempt_limit_stop(
    prior_attempts: f64,
    action: String,
    limit: f64,
) -> Result<String, String> {
    let _ = (&prior_attempts, &action, &limit);
    unimplemented!("port `attemptLimitStop` from apps/desktop/src/main/supervisor/attemptLimit.ts")
}

/// Port of `isAttemptLimitStop` (`apps/desktop/src/main/supervisor/attemptLimit.ts:18`).
pub fn is_attempt_limit_stop(body: String) -> Result<bool, String> {
    let _ = &body;
    unimplemented!(
        "port `isAttemptLimitStop` from apps/desktop/src/main/supervisor/attemptLimit.ts"
    )
}

/// Port of `gateRefusalLine` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:33`).
pub fn gate_refusal_line(refusal: serde_json::Value) -> Result<String, String> {
    let _ = &refusal;
    unimplemented!(
        "port `gateRefusalLine` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `touchesHoldLine` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:81`).
pub fn touches_hold_line(blocker: serde_json::Value) -> Result<String, String> {
    let _ = &blocker;
    unimplemented!(
        "port `touchesHoldLine` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `gateWords` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:107`).
pub fn gate_words(blocker: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &blocker;
    unimplemented!("port `gateWords` from apps/desktop/src/main/supervisor/dispatchBlockers.ts")
}

/// Port of `blockerWords` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:210`).
pub fn blocker_words(blocker: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &blocker;
    unimplemented!("port `blockerWords` from apps/desktop/src/main/supervisor/dispatchBlockers.ts")
}

/// Port of `unrunnableStepNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:415`).
pub fn unrunnable_step_note(
    step_name: String,
    blocker: serde_json::Value,
) -> Result<String, String> {
    let _ = (&step_name, &blocker);
    unimplemented!(
        "port `unrunnableStepNote` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `rerunRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:429`).
pub fn rerun_refusal(
    step: serde_json::Value,
    blocker: serde_json::Value,
) -> Result<String, String> {
    let _ = (&step, &blocker);
    unimplemented!("port `rerunRefusal` from apps/desktop/src/main/supervisor/dispatchBlockers.ts")
}

/// Port of `pullRequestHoldNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:455`).
pub fn pull_request_hold_note(
    step_name: String,
    blocker: serde_json::Value,
) -> Result<String, String> {
    let _ = (&step_name, &blocker);
    unimplemented!(
        "port `pullRequestHoldNote` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `touchesHoldNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:465`).
pub fn touches_hold_note(step_name: String, blocker: serde_json::Value) -> Result<String, String> {
    let _ = (&step_name, &blocker);
    unimplemented!(
        "port `touchesHoldNote` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `archivedAgentRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:489`).
pub fn archived_agent_refusal(blocker: serde_json::Value, did: String) -> Result<String, String> {
    let _ = (&blocker, &did);
    unimplemented!(
        "port `archivedAgentRefusal` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `outOfProjectMentionRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:525`).
pub fn out_of_project_mention_refusal(words: serde_json::Value) -> Result<String, String> {
    let _ = &words;
    unimplemented!(
        "port `outOfProjectMentionRefusal` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `outOfProjectDispatchRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:537`).
pub fn out_of_project_dispatch_refusal(words: serde_json::Value) -> Result<String, String> {
    let _ = &words;
    unimplemented!(
        "port `outOfProjectDispatchRefusal` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `outOfProjectRecoveryNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:554`).
pub fn out_of_project_recovery_note(
    words: serde_json::Value,
    what: String,
    role: String,
) -> Result<String, String> {
    let _ = (&words, &what, &role);
    unimplemented!(
        "port `outOfProjectRecoveryNote` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `mentionDepthRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:575`).
pub fn mention_depth_refusal(blocker: serde_json::Value) -> Result<String, String> {
    let _ = &blocker;
    unimplemented!(
        "port `mentionDepthRefusal` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `resumeOutlook` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:593`).
pub fn resume_outlook(
    step_name: String,
    blocker: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&step_name, &blocker);
    unimplemented!("port `resumeOutlook` from apps/desktop/src/main/supervisor/dispatchBlockers.ts")
}

/// Port of `stoppedByHandNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:624`).
pub fn stopped_by_hand_note(
    step_name: String,
    rerun_with: Option<String>,
) -> Result<String, String> {
    let _ = (&step_name, &rerun_with);
    unimplemented!(
        "port `stoppedByHandNote` from apps/desktop/src/main/supervisor/dispatchBlockers.ts"
    )
}

/// Port of `blockedByActiveRunRefusal` (`apps/desktop/src/main/supervisor/itemLock.ts:138`).
pub fn blocked_by_active_run_refusal(
    action: String,
    interrupt: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&action, &interrupt);
    unimplemented!(
        "port `blockedByActiveRunRefusal` from apps/desktop/src/main/supervisor/itemLock.ts"
    )
}

/// Port of `runtimeOf` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:54`).
pub fn runtime_of(agent: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &agent;
    unimplemented!("port `runtimeOf` from apps/desktop/src/main/supervisor/runtimeBlocks.ts")
}

/// Port of `runtimeLabel` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:60`).
pub fn runtime_label(runtime: serde_json::Value) -> Result<String, String> {
    let _ = &runtime;
    unimplemented!("port `runtimeLabel` from apps/desktop/src/main/supervisor/runtimeBlocks.ts")
}

/// Port of `runtimeHoldNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:131`).
pub fn runtime_hold_note(runtime: serde_json::Value) -> Result<String, String> {
    let _ = &runtime;
    unimplemented!("port `runtimeHoldNote` from apps/desktop/src/main/supervisor/runtimeBlocks.ts")
}

/// Port of `signInStopError` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:147`).
pub fn sign_in_stop_error(message: String) -> Result<String, String> {
    let _ = &message;
    unimplemented!("port `signInStopError` from apps/desktop/src/main/supervisor/runtimeBlocks.ts")
}

/// Port of `isSignInStop` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:152`).
pub fn is_sign_in_stop(error: Option<String>) -> Result<bool, String> {
    let _ = &error;
    unimplemented!("port `isSignInStop` from apps/desktop/src/main/supervisor/runtimeBlocks.ts")
}

/// Port of `runtimeSignInStopNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:161`).
pub fn runtime_sign_in_stop_note(
    runtime: serde_json::Value,
    said: String,
) -> Result<String, String> {
    let _ = (&runtime, &said);
    unimplemented!(
        "port `runtimeSignInStopNote` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `toldOfRuntimeHold` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:176`).
pub fn told_of_runtime_hold(body: String, runtime: serde_json::Value) -> Result<bool, String> {
    let _ = (&body, &runtime);
    unimplemented!(
        "port `toldOfRuntimeHold` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `runtimeSignInMessage` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:181`).
pub fn runtime_sign_in_message(facts: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &facts;
    unimplemented!(
        "port `runtimeSignInMessage` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `runtimeLimitHoldPrefix` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:230`).
pub fn runtime_limit_hold_prefix(runtime: serde_json::Value) -> Result<String, String> {
    let _ = &runtime;
    unimplemented!(
        "port `runtimeLimitHoldPrefix` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `runtimeLimitHoldNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:239`).
pub fn runtime_limit_hold_note(
    runtime: serde_json::Value,
    quota: serde_json::Value,
    now: f64,
) -> Result<String, String> {
    let _ = (&runtime, &quota, &now);
    unimplemented!(
        "port `runtimeLimitHoldNote` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `runtimeLimitStopNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:248`).
pub fn runtime_limit_stop_note(
    runtime: serde_json::Value,
    reason: String,
) -> Result<String, String> {
    let _ = (&runtime, &reason);
    unimplemented!(
        "port `runtimeLimitStopNote` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `runtimeLimitMessage` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:253`).
pub fn runtime_limit_message(facts: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &facts;
    unimplemented!(
        "port `runtimeLimitMessage` from apps/desktop/src/main/supervisor/runtimeBlocks.ts"
    )
}

/// Port of `humanCommentsSince` (`apps/desktop/src/main/supervisor/stepAttribution.ts:163`).
pub fn human_comments_since(
    comments: Vec<serde_json::Value>,
    prior_run: Option<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&comments, &prior_run);
    unimplemented!(
        "port `humanCommentsSince` from apps/desktop/src/main/supervisor/stepAttribution.ts"
    )
}

/// Port of `lastRunOf` (`apps/desktop/src/main/supervisor/stepAttribution.ts:190`).
pub fn last_run_of(
    runs: Vec<serde_json::Value>,
    agent_id: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&runs, &agent_id);
    unimplemented!("port `lastRunOf` from apps/desktop/src/main/supervisor/stepAttribution.ts")
}
