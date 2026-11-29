//! JS bindings for `apps/desktop/src/main/supervisor/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `attemptLimitStop`.
fn attempt_limit_stop_inner(
    prior_attempts: f64,
    action: String,
    limit: f64,
) -> Result<String, String> {
    let out = port::attempt_limit_stop(prior_attempts, action, limit)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "attemptLimitStop")]
pub fn attempt_limit_stop(
    prior_attempts: f64,
    action: String,
    limit: f64,
) -> Result<String, JsError> {
    attempt_limit_stop_inner(prior_attempts, action, limit).map_err(|e| JsError::new(&e))
}

/// `isAttemptLimitStop`.
fn is_attempt_limit_stop_inner(body: String) -> Result<bool, String> {
    let out = port::is_attempt_limit_stop(body)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isAttemptLimitStop")]
pub fn is_attempt_limit_stop(body: String) -> Result<bool, JsError> {
    is_attempt_limit_stop_inner(body).map_err(|e| JsError::new(&e))
}

/// `gateRefusalLine`.
fn gate_refusal_line_inner(refusal: String) -> Result<String, String> {
    let refusal = crate::js::from_json(&refusal)?;
    let out = port::gate_refusal_line(refusal)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "gateRefusalLine")]
pub fn gate_refusal_line(refusal: String) -> Result<String, JsError> {
    gate_refusal_line_inner(refusal).map_err(|e| JsError::new(&e))
}

/// `touchesHoldLine`.
fn touches_hold_line_inner(blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::touches_hold_line(blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "touchesHoldLine")]
pub fn touches_hold_line(blocker: String) -> Result<String, JsError> {
    touches_hold_line_inner(blocker).map_err(|e| JsError::new(&e))
}

/// `gateWords`.
fn gate_words_inner(blocker: String) -> Result<Option<String>, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::gate_words(blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "gateWords")]
pub fn gate_words(blocker: String) -> Result<Option<String>, JsError> {
    gate_words_inner(blocker).map_err(|e| JsError::new(&e))
}

/// `blockerWords`.
fn blocker_words_inner(blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::blocker_words(blocker)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "blockerWords")]
pub fn blocker_words(blocker: String) -> Result<String, JsError> {
    blocker_words_inner(blocker).map_err(|e| JsError::new(&e))
}

/// `unrunnableStepNote`.
fn unrunnable_step_note_inner(step_name: String, blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::unrunnable_step_note(step_name, blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "unrunnableStepNote")]
pub fn unrunnable_step_note(step_name: String, blocker: String) -> Result<String, JsError> {
    unrunnable_step_note_inner(step_name, blocker).map_err(|e| JsError::new(&e))
}

/// `rerunRefusal`.
fn rerun_refusal_inner(step: String, blocker: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::rerun_refusal(step, blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "rerunRefusal")]
pub fn rerun_refusal(step: String, blocker: String) -> Result<String, JsError> {
    rerun_refusal_inner(step, blocker).map_err(|e| JsError::new(&e))
}

/// `pullRequestHoldNote`.
fn pull_request_hold_note_inner(step_name: String, blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::pull_request_hold_note(step_name, blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "pullRequestHoldNote")]
pub fn pull_request_hold_note(step_name: String, blocker: String) -> Result<String, JsError> {
    pull_request_hold_note_inner(step_name, blocker).map_err(|e| JsError::new(&e))
}

/// `touchesHoldNote`.
fn touches_hold_note_inner(step_name: String, blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::touches_hold_note(step_name, blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "touchesHoldNote")]
pub fn touches_hold_note(step_name: String, blocker: String) -> Result<String, JsError> {
    touches_hold_note_inner(step_name, blocker).map_err(|e| JsError::new(&e))
}

/// `archivedAgentRefusal`.
fn archived_agent_refusal_inner(blocker: String, did: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::archived_agent_refusal(blocker, did)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "archivedAgentRefusal")]
pub fn archived_agent_refusal(blocker: String, did: String) -> Result<String, JsError> {
    archived_agent_refusal_inner(blocker, did).map_err(|e| JsError::new(&e))
}

/// `outOfProjectMentionRefusal`.
fn out_of_project_mention_refusal_inner(words: String) -> Result<String, String> {
    let words = crate::js::from_json(&words)?;
    let out = port::out_of_project_mention_refusal(words)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "outOfProjectMentionRefusal")]
pub fn out_of_project_mention_refusal(words: String) -> Result<String, JsError> {
    out_of_project_mention_refusal_inner(words).map_err(|e| JsError::new(&e))
}

/// `outOfProjectDispatchRefusal`.
fn out_of_project_dispatch_refusal_inner(words: String) -> Result<String, String> {
    let words = crate::js::from_json(&words)?;
    let out = port::out_of_project_dispatch_refusal(words)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "outOfProjectDispatchRefusal")]
pub fn out_of_project_dispatch_refusal(words: String) -> Result<String, JsError> {
    out_of_project_dispatch_refusal_inner(words).map_err(|e| JsError::new(&e))
}

/// `outOfProjectRecoveryNote`.
fn out_of_project_recovery_note_inner(
    words: String,
    what: String,
    role: String,
) -> Result<String, String> {
    let words = crate::js::from_json(&words)?;
    let out = port::out_of_project_recovery_note(words, what, role)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "outOfProjectRecoveryNote")]
pub fn out_of_project_recovery_note(
    words: String,
    what: String,
    role: String,
) -> Result<String, JsError> {
    out_of_project_recovery_note_inner(words, what, role).map_err(|e| JsError::new(&e))
}

/// `mentionDepthRefusal`.
fn mention_depth_refusal_inner(blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::mention_depth_refusal(blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "mentionDepthRefusal")]
pub fn mention_depth_refusal(blocker: String) -> Result<String, JsError> {
    mention_depth_refusal_inner(blocker).map_err(|e| JsError::new(&e))
}

/// `resumeOutlook`.
fn resume_outlook_inner(step_name: String, blocker: String) -> Result<String, String> {
    let blocker = crate::js::from_json(&blocker)?;
    let out = port::resume_outlook(step_name, blocker)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "resumeOutlook")]
pub fn resume_outlook(step_name: String, blocker: String) -> Result<String, JsError> {
    resume_outlook_inner(step_name, blocker).map_err(|e| JsError::new(&e))
}

/// `stoppedByHandNote`.
fn stopped_by_hand_note_inner(
    step_name: String,
    rerun_with: Option<String>,
) -> Result<String, String> {
    let out = port::stopped_by_hand_note(step_name, rerun_with)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "stoppedByHandNote")]
pub fn stopped_by_hand_note(
    step_name: String,
    rerun_with: Option<String>,
) -> Result<String, JsError> {
    stopped_by_hand_note_inner(step_name, rerun_with).map_err(|e| JsError::new(&e))
}

/// `blockedByActiveRunRefusal`.
fn blocked_by_active_run_refusal_inner(
    action: String,
    interrupt: String,
) -> Result<String, String> {
    let interrupt = crate::js::from_json(&interrupt)?;
    let out = port::blocked_by_active_run_refusal(action, interrupt)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "blockedByActiveRunRefusal")]
pub fn blocked_by_active_run_refusal(action: String, interrupt: String) -> Result<String, JsError> {
    blocked_by_active_run_refusal_inner(action, interrupt).map_err(|e| JsError::new(&e))
}

/// `runtimeOf`.
fn runtime_of_inner(agent: String) -> Result<String, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::runtime_of(agent)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "runtimeOf")]
pub fn runtime_of(agent: String) -> Result<String, JsError> {
    runtime_of_inner(agent).map_err(|e| JsError::new(&e))
}

/// `runtimeLabel`.
fn runtime_label_inner(runtime: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::runtime_label(runtime)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeLabel")]
pub fn runtime_label(runtime: String) -> Result<String, JsError> {
    runtime_label_inner(runtime).map_err(|e| JsError::new(&e))
}

/// `runtimeHoldNote`.
fn runtime_hold_note_inner(runtime: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::runtime_hold_note(runtime)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeHoldNote")]
pub fn runtime_hold_note(runtime: String) -> Result<String, JsError> {
    runtime_hold_note_inner(runtime).map_err(|e| JsError::new(&e))
}

/// `signInStopError`.
fn sign_in_stop_error_inner(message: String) -> Result<String, String> {
    let out = port::sign_in_stop_error(message)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "signInStopError")]
pub fn sign_in_stop_error(message: String) -> Result<String, JsError> {
    sign_in_stop_error_inner(message).map_err(|e| JsError::new(&e))
}

/// `isSignInStop`.
fn is_sign_in_stop_inner(error: Option<String>) -> Result<bool, String> {
    let out = port::is_sign_in_stop(error)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isSignInStop")]
pub fn is_sign_in_stop(error: Option<String>) -> Result<bool, JsError> {
    is_sign_in_stop_inner(error).map_err(|e| JsError::new(&e))
}

/// `runtimeSignInStopNote`.
fn runtime_sign_in_stop_note_inner(runtime: String, said: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::runtime_sign_in_stop_note(runtime, said)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeSignInStopNote")]
pub fn runtime_sign_in_stop_note(runtime: String, said: String) -> Result<String, JsError> {
    runtime_sign_in_stop_note_inner(runtime, said).map_err(|e| JsError::new(&e))
}

/// `toldOfRuntimeHold`.
fn told_of_runtime_hold_inner(body: String, runtime: String) -> Result<bool, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::told_of_runtime_hold(body, runtime)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "toldOfRuntimeHold")]
pub fn told_of_runtime_hold(body: String, runtime: String) -> Result<bool, JsError> {
    told_of_runtime_hold_inner(body, runtime).map_err(|e| JsError::new(&e))
}

/// `runtimeSignInMessage`.
fn runtime_sign_in_message_inner(facts: String) -> Result<String, String> {
    let facts = crate::js::from_json(&facts)?;
    let out = port::runtime_sign_in_message(facts)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "runtimeSignInMessage")]
pub fn runtime_sign_in_message(facts: String) -> Result<String, JsError> {
    runtime_sign_in_message_inner(facts).map_err(|e| JsError::new(&e))
}

/// `runtimeLimitHoldPrefix`.
fn runtime_limit_hold_prefix_inner(runtime: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::runtime_limit_hold_prefix(runtime)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeLimitHoldPrefix")]
pub fn runtime_limit_hold_prefix(runtime: String) -> Result<String, JsError> {
    runtime_limit_hold_prefix_inner(runtime).map_err(|e| JsError::new(&e))
}

/// `runtimeLimitHoldNote`.
fn runtime_limit_hold_note_inner(
    runtime: String,
    quota: String,
    now: f64,
) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let quota = crate::js::from_json(&quota)?;
    let out = port::runtime_limit_hold_note(runtime, quota, now)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeLimitHoldNote")]
pub fn runtime_limit_hold_note(
    runtime: String,
    quota: String,
    now: f64,
) -> Result<String, JsError> {
    runtime_limit_hold_note_inner(runtime, quota, now).map_err(|e| JsError::new(&e))
}

/// `runtimeLimitStopNote`.
fn runtime_limit_stop_note_inner(runtime: String, reason: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let out = port::runtime_limit_stop_note(runtime, reason)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runtimeLimitStopNote")]
pub fn runtime_limit_stop_note(runtime: String, reason: String) -> Result<String, JsError> {
    runtime_limit_stop_note_inner(runtime, reason).map_err(|e| JsError::new(&e))
}

/// `runtimeLimitMessage`.
fn runtime_limit_message_inner(facts: String) -> Result<String, String> {
    let facts = crate::js::from_json(&facts)?;
    let out = port::runtime_limit_message(facts)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "runtimeLimitMessage")]
pub fn runtime_limit_message(facts: String) -> Result<String, JsError> {
    runtime_limit_message_inner(facts).map_err(|e| JsError::new(&e))
}

/// `humanCommentsSince`.
fn human_comments_since_inner(comments: String, prior_run: String) -> Result<String, String> {
    let comments = crate::js::from_json(&comments)?;
    let prior_run = crate::js::from_json(&prior_run)?;
    let out = port::human_comments_since(comments, prior_run)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "humanCommentsSince")]
pub fn human_comments_since(comments: String, prior_run: String) -> Result<String, JsError> {
    human_comments_since_inner(comments, prior_run).map_err(|e| JsError::new(&e))
}

/// `lastRunOf`.
fn last_run_of_inner(runs: String, agent_id: String) -> Result<String, String> {
    let runs = crate::js::from_json(&runs)?;
    let agent_id = crate::js::from_json(&agent_id)?;
    let out = port::last_run_of(runs, agent_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "lastRunOf")]
pub fn last_run_of(runs: String, agent_id: String) -> Result<String, JsError> {
    last_run_of_inner(runs, agent_id).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "rustAnythingWireOut")]
pub fn rust_anything_wire_out() -> u32 {
    WIRE_OUT.with(|b| b.borrow().as_ptr() as usize as u32)
}

/// Reads `len` argument bytes, runs `f`, and keeps its result for `rustAnythingWireOut`.
fn wire_io(
    len: u32,
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> Result<u32, JsError> {
    let input = WIRE_IN.with(|b| std::mem::take(&mut *b.borrow_mut()));
    let mut w = wire::Writer::default();
    let result = f(
        &mut wire::Reader::new(&input[..(len as usize).min(input.len())]),
        &mut w,
    );
    WIRE_IN.with(|b| *b.borrow_mut() = input);
    match result {
        // A result of another shape than the TS type: JS runs the call through JSON.
        Err(e) if e.starts_with(wire::MISMATCH) => return Ok(u32::MAX),
        other => other.map_err(|e| JsError::new(&e))?,
    }
    let n = w.0.len();
    WIRE_OUT.with(|b| *b.borrow_mut() = w.0);
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

static S_GATE_REFUSAL_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `gateRefusalLine` over the binary wire.
#[wasm_bindgen(js_name = "gateRefusalLineWire")]
pub fn gate_refusal_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let refusal: serde_json::Value = wire::read_value(r, &S_GATE_REFUSAL_LINE_0)?;
        let out = &port::gate_refusal_line(refusal)?;
        w.string16(out);
        Ok(())
    })
}

static S_TOUCHES_HOLD_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `touchesHoldLine` over the binary wire.
#[wasm_bindgen(js_name = "touchesHoldLineWire")]
pub fn touches_hold_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let blocker: serde_json::Value = wire::read_value(r, &S_TOUCHES_HOLD_LINE_0)?;
        let out = &port::touches_hold_line(blocker)?;
        w.string16(out);
        Ok(())
    })
}

static S_GATE_WORDS_0: wire::Schema = wire::Schema::Dyn;

/// `gateWords` over the binary wire.
#[wasm_bindgen(js_name = "gateWordsWire")]
pub fn gate_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let blocker: serde_json::Value = wire::read_value(r, &S_GATE_WORDS_0)?;
        let out = &port::gate_words(blocker)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_BLOCKER_WORDS_0: wire::Schema = wire::Schema::Dyn;
static S_BLOCKER_WORDS_OUT: wire::Schema = wire::Schema::Obj(&[
    ("condition", wire::Schema::Str16),
    ("fix", wire::Schema::Str16),
]);

/// `blockerWords` over the binary wire.
#[wasm_bindgen(js_name = "blockerWordsWire")]
pub fn blocker_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let blocker: serde_json::Value = wire::read_value(r, &S_BLOCKER_WORDS_0)?;
        let out = &port::blocker_words(blocker)?;
        wire::write_value(w, out, &S_BLOCKER_WORDS_OUT)?;
        Ok(())
    })
}

static S_UNRUNNABLE_STEP_NOTE_1: wire::Schema = wire::Schema::Dyn;

/// `unrunnableStepNote` over the binary wire.
#[wasm_bindgen(js_name = "unrunnableStepNoteWire")]
pub fn unrunnable_step_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step_name: String = r.string16()?;
        let blocker: serde_json::Value = wire::read_value(r, &S_UNRUNNABLE_STEP_NOTE_1)?;
        let out = &port::unrunnable_step_note(step_name, blocker)?;
        w.string16(out);
        Ok(())
    })
}

static S_RERUN_REFUSAL_0: wire::Schema = wire::Schema::Dyn;
static S_RERUN_REFUSAL_1: wire::Schema = wire::Schema::Dyn;

/// `rerunRefusal` over the binary wire.
#[wasm_bindgen(js_name = "rerunRefusalWire")]
pub fn rerun_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: serde_json::Value = wire::read_value(r, &S_RERUN_REFUSAL_0)?;
        let blocker: serde_json::Value = wire::read_value(r, &S_RERUN_REFUSAL_1)?;
        let out = &port::rerun_refusal(step, blocker)?;
        w.string16(out);
        Ok(())
    })
}

static S_PULL_REQUEST_HOLD_NOTE_1: wire::Schema = wire::Schema::Dyn;

/// `pullRequestHoldNote` over the binary wire.
#[wasm_bindgen(js_name = "pullRequestHoldNoteWire")]
pub fn pull_request_hold_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step_name: String = r.string16()?;
        let blocker: serde_json::Value = wire::read_value(r, &S_PULL_REQUEST_HOLD_NOTE_1)?;
        let out = &port::pull_request_hold_note(step_name, blocker)?;
        w.string16(out);
        Ok(())
    })
}

static S_TOUCHES_HOLD_NOTE_1: wire::Schema = wire::Schema::Dyn;

/// `touchesHoldNote` over the binary wire.
#[wasm_bindgen(js_name = "touchesHoldNoteWire")]
pub fn touches_hold_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step_name: String = r.string16()?;
        let blocker: serde_json::Value = wire::read_value(r, &S_TOUCHES_HOLD_NOTE_1)?;
        let out = &port::touches_hold_note(step_name, blocker)?;
        w.string16(out);
        Ok(())
    })
}

static S_ARCHIVED_AGENT_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `archivedAgentRefusal` over the binary wire.
#[wasm_bindgen(js_name = "archivedAgentRefusalWire")]
pub fn archived_agent_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let blocker: serde_json::Value = wire::read_value(r, &S_ARCHIVED_AGENT_REFUSAL_0)?;
        let did: String = r.string16()?;
        let out = &port::archived_agent_refusal(blocker, did)?;
        w.string16(out);
        Ok(())
    })
}

static S_OUT_OF_PROJECT_MENTION_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `outOfProjectMentionRefusal` over the binary wire.
#[wasm_bindgen(js_name = "outOfProjectMentionRefusalWire")]
pub fn out_of_project_mention_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let words: serde_json::Value = wire::read_value(r, &S_OUT_OF_PROJECT_MENTION_REFUSAL_0)?;
        let out = &port::out_of_project_mention_refusal(words)?;
        w.string16(out);
        Ok(())
    })
}

static S_OUT_OF_PROJECT_DISPATCH_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `outOfProjectDispatchRefusal` over the binary wire.
#[wasm_bindgen(js_name = "outOfProjectDispatchRefusalWire")]
pub fn out_of_project_dispatch_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let words: serde_json::Value = wire::read_value(r, &S_OUT_OF_PROJECT_DISPATCH_REFUSAL_0)?;
        let out = &port::out_of_project_dispatch_refusal(words)?;
        w.string16(out);
        Ok(())
    })
}

static S_OUT_OF_PROJECT_RECOVERY_NOTE_0: wire::Schema = wire::Schema::Dyn;

/// `outOfProjectRecoveryNote` over the binary wire.
#[wasm_bindgen(js_name = "outOfProjectRecoveryNoteWire")]
pub fn out_of_project_recovery_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let words: serde_json::Value = wire::read_value(r, &S_OUT_OF_PROJECT_RECOVERY_NOTE_0)?;
        let what: String = r.string16()?;
        let role: String = r.string16()?;
        let out = &port::out_of_project_recovery_note(words, what, role)?;
        w.string16(out);
        Ok(())
    })
}

static S_MENTION_DEPTH_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `mentionDepthRefusal` over the binary wire.
#[wasm_bindgen(js_name = "mentionDepthRefusalWire")]
pub fn mention_depth_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let blocker: serde_json::Value = wire::read_value(r, &S_MENTION_DEPTH_REFUSAL_0)?;
        let out = &port::mention_depth_refusal(blocker)?;
        w.string16(out);
        Ok(())
    })
}

/// `resumeOutlook` over the binary wire.
#[wasm_bindgen(js_name = "resumeOutlookWire")]
pub fn resume_outlook_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step_name: String = r.string16()?;
        let blocker: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::resume_outlook(step_name, blocker)?;
        w.string16(out);
        Ok(())
    })
}

/// `blockedByActiveRunRefusal` over the binary wire.
#[wasm_bindgen(js_name = "blockedByActiveRunRefusalWire")]
pub fn blocked_by_active_run_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let action: String = r.string16()?;
        let interrupt: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::blocked_by_active_run_refusal(action, interrupt)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_OF_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeOf` over the binary wire.
#[wasm_bindgen(js_name = "runtimeOfWire")]
pub fn runtime_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: serde_json::Value = wire::read_value(r, &S_RUNTIME_OF_0)?;
        let out = &port::runtime_of(agent)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_RUNTIME_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeLabel` over the binary wire.
#[wasm_bindgen(js_name = "runtimeLabelWire")]
pub fn runtime_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_LABEL_0)?;
        let out = &port::runtime_label(runtime)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_HOLD_NOTE_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeHoldNote` over the binary wire.
#[wasm_bindgen(js_name = "runtimeHoldNoteWire")]
pub fn runtime_hold_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_HOLD_NOTE_0)?;
        let out = &port::runtime_hold_note(runtime)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_SIGN_IN_STOP_NOTE_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeSignInStopNote` over the binary wire.
#[wasm_bindgen(js_name = "runtimeSignInStopNoteWire")]
pub fn runtime_sign_in_stop_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_SIGN_IN_STOP_NOTE_0)?;
        let said: String = r.string16()?;
        let out = &port::runtime_sign_in_stop_note(runtime, said)?;
        w.string16(out);
        Ok(())
    })
}

static S_TOLD_OF_RUNTIME_HOLD_1: wire::Schema = wire::Schema::Dyn;

/// `toldOfRuntimeHold` over the binary wire.
#[wasm_bindgen(js_name = "toldOfRuntimeHoldWire")]
pub fn told_of_runtime_hold_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let body: String = r.string16()?;
        let runtime: serde_json::Value = wire::read_value(r, &S_TOLD_OF_RUNTIME_HOLD_1)?;
        let out = &port::told_of_runtime_hold(body, runtime)?;
        w.bool(*out);
        Ok(())
    })
}

static S_RUNTIME_SIGN_IN_MESSAGE_0: wire::Schema = wire::Schema::Dyn;
static S_RUNTIME_SIGN_IN_MESSAGE_OUT: wire::Schema = wire::Schema::Obj(&[
    ("body", wire::Schema::Str16),
    ("options", wire::Schema::List(&wire::Schema::Dyn)),
]);

/// `runtimeSignInMessage` over the binary wire.
#[wasm_bindgen(js_name = "runtimeSignInMessageWire")]
pub fn runtime_sign_in_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let facts: serde_json::Value = wire::read_value(r, &S_RUNTIME_SIGN_IN_MESSAGE_0)?;
        let out = &port::runtime_sign_in_message(facts)?;
        wire::write_value(w, out, &S_RUNTIME_SIGN_IN_MESSAGE_OUT)?;
        Ok(())
    })
}

static S_RUNTIME_LIMIT_HOLD_PREFIX_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeLimitHoldPrefix` over the binary wire.
#[wasm_bindgen(js_name = "runtimeLimitHoldPrefixWire")]
pub fn runtime_limit_hold_prefix_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_LIMIT_HOLD_PREFIX_0)?;
        let out = &port::runtime_limit_hold_prefix(runtime)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_LIMIT_HOLD_NOTE_0: wire::Schema = wire::Schema::Dyn;
static S_RUNTIME_LIMIT_HOLD_NOTE_1: wire::Schema = wire::Schema::Dyn;

/// `runtimeLimitHoldNote` over the binary wire.
#[wasm_bindgen(js_name = "runtimeLimitHoldNoteWire")]
pub fn runtime_limit_hold_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_LIMIT_HOLD_NOTE_0)?;
        let quota: serde_json::Value = wire::read_value(r, &S_RUNTIME_LIMIT_HOLD_NOTE_1)?;
        let now: f64 = r.f64()?;
        let out = &port::runtime_limit_hold_note(runtime, quota, now)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_LIMIT_STOP_NOTE_0: wire::Schema = wire::Schema::Dyn;

/// `runtimeLimitStopNote` over the binary wire.
#[wasm_bindgen(js_name = "runtimeLimitStopNoteWire")]
pub fn runtime_limit_stop_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: serde_json::Value = wire::read_value(r, &S_RUNTIME_LIMIT_STOP_NOTE_0)?;
        let reason: String = r.string16()?;
        let out = &port::runtime_limit_stop_note(runtime, reason)?;
        w.string16(out);
        Ok(())
    })
}

static S_RUNTIME_LIMIT_MESSAGE_0: wire::Schema = wire::Schema::Dyn;
static S_RUNTIME_LIMIT_MESSAGE_OUT: wire::Schema = wire::Schema::Obj(&[
    ("body", wire::Schema::Str16),
    ("options", wire::Schema::List(&wire::Schema::Dyn)),
]);

/// `runtimeLimitMessage` over the binary wire.
#[wasm_bindgen(js_name = "runtimeLimitMessageWire")]
pub fn runtime_limit_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let facts: serde_json::Value = wire::read_value(r, &S_RUNTIME_LIMIT_MESSAGE_0)?;
        let out = &port::runtime_limit_message(facts)?;
        wire::write_value(w, out, &S_RUNTIME_LIMIT_MESSAGE_OUT)?;
        Ok(())
    })
}

static S_HUMAN_COMMENTS_SINCE_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("itemId", wire::Schema::Str16),
    ("authorType", wire::Schema::Str16),
    ("authorId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("runId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("parentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("body", wire::Schema::Str16),
    ("kind", wire::Schema::Dyn),
    (
        "options",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
    ),
    (
        "attachments",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            ("id", wire::Schema::Dyn),
            ("itemId", wire::Schema::Dyn),
            ("commentId", wire::Schema::Dyn),
            ("kind", wire::Schema::Str16),
            ("path", wire::Schema::Str16),
            ("name", wire::Schema::Str16),
            ("mimeType", wire::Schema::Str16),
            ("size", wire::Schema::Num),
            ("origin", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "synchronizationState",
                wire::Schema::OptJs(&wire::Schema::Str16),
            ),
        ]))),
    ),
    ("pinned", wire::Schema::Bool),
    ("jiraCommentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("createdAt", wire::Schema::Num),
]));
static S_HUMAN_COMMENTS_SINCE_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("itemId", wire::Schema::Str16),
    ("authorType", wire::Schema::Str16),
    ("authorId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("runId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("parentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("body", wire::Schema::Str16),
    ("kind", wire::Schema::Dyn),
    (
        "options",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Dyn)),
    ),
    (
        "attachments",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            ("id", wire::Schema::Dyn),
            ("itemId", wire::Schema::Dyn),
            ("commentId", wire::Schema::Dyn),
            ("kind", wire::Schema::Str16),
            ("path", wire::Schema::Str16),
            ("name", wire::Schema::Str16),
            ("mimeType", wire::Schema::Str16),
            ("size", wire::Schema::Num),
            ("origin", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "synchronizationState",
                wire::Schema::OptJs(&wire::Schema::Str16),
            ),
        ]))),
    ),
    ("pinned", wire::Schema::Bool),
    ("jiraCommentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("createdAt", wire::Schema::Num),
]));

/// `humanCommentsSince` over the binary wire.
#[wasm_bindgen(js_name = "humanCommentsSinceWire")]
pub fn human_comments_since_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let comments: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_HUMAN_COMMENTS_SINCE_0.inner()))?;
        let prior_run: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::human_comments_since(comments, prior_run)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_HUMAN_COMMENTS_SINCE_OUT.inner())?;
        }
        Ok(())
    })
}

static S_LAST_RUN_OF_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("itemId", wire::Schema::Str16),
    ("agentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("action", wire::Schema::Str16),
    ("stepId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("status", wire::Schema::Str16),
    ("threadId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("runtimeSource", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "instructionsHash",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    (
        "agentAttachmentsHash",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    ("itemFilesHash", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("threadLost", wire::Schema::Bool),
    ("interruption", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("cwd", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("pid", wire::Schema::OptJs(&wire::Schema::Num)),
    ("initiationId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("attempt", wire::Schema::Num),
    (
        "result",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    (
        "verification",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    (
        "checks",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Dyn),
            ("passed", wire::Schema::Dyn),
            ("describes", wire::Schema::Dyn),
        ]))),
    ),
    ("error", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("tokensIn", wire::Schema::OptJs(&wire::Schema::Num)),
    ("tokensOut", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheReadTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheWriteTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turns", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turnsScope", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("costCents", wire::Schema::OptJs(&wire::Schema::Num)),
    ("startedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("endedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("dryRun", wire::Schema::Bool),
    ("updatedAt", wire::Schema::Num),
]));
static S_LAST_RUN_OF_1: wire::Schema = wire::Schema::Dyn;
static S_LAST_RUN_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("itemId", wire::Schema::Str16),
    ("agentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("action", wire::Schema::Str16),
    ("stepId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("status", wire::Schema::Str16),
    ("threadId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("runtimeSource", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "instructionsHash",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    (
        "agentAttachmentsHash",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    ("itemFilesHash", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("threadLost", wire::Schema::Bool),
    ("interruption", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("cwd", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("pid", wire::Schema::OptJs(&wire::Schema::Num)),
    ("initiationId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("attempt", wire::Schema::Num),
    (
        "result",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    (
        "verification",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    (
        "checks",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Dyn),
            ("passed", wire::Schema::Dyn),
            ("describes", wire::Schema::Dyn),
        ]))),
    ),
    ("error", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("tokensIn", wire::Schema::OptJs(&wire::Schema::Num)),
    ("tokensOut", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheReadTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheWriteTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turns", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turnsScope", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("costCents", wire::Schema::OptJs(&wire::Schema::Num)),
    ("startedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("endedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("dryRun", wire::Schema::Bool),
    ("updatedAt", wire::Schema::Num),
]));

/// `lastRunOf` over the binary wire.
#[wasm_bindgen(js_name = "lastRunOfWire")]
pub fn last_run_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runs: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_LAST_RUN_OF_0.inner()))?;
        let agent_id: serde_json::Value = wire::read_value(r, &S_LAST_RUN_OF_1)?;
        let out = &port::last_run_of(runs, agent_id)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_LAST_RUN_OF_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}
