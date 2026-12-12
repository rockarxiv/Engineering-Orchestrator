//! `packages/core/src/schemas/skills.ts`: the bindings of rust/core-schemas-skills-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-skills-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_skills_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `skillInRunScope`.
fn skill_in_run_scope_inner(scope: String, run: String) -> Result<String, String> {
    let scope = crate::js::from_json(&scope)?;
    let run = crate::js::from_json(&run)?;
    let out = port::skill_in_run_scope(scope, run)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillInRunScope")]
pub fn skill_in_run_scope(scope: String, run: String) -> Result<String, JsError> {
    skill_in_run_scope_inner(scope, run).map_err(|e| JsError::new(&e))
}

/// `skillsForRun`.
fn skills_for_run_inner(skills: String, run: String) -> Result<String, String> {
    let skills = crate::js::from_json(&skills)?;
    let run = crate::js::from_json(&run)?;
    let out = port::skills_for_run(skills, run)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillsForRun")]
pub fn skills_for_run(skills: String, run: String) -> Result<String, JsError> {
    skills_for_run_inner(skills, run).map_err(|e| JsError::new(&e))
}

/// `skillAuthorLabel`.
fn skill_author_label_inner(author: String) -> Result<String, String> {
    let author = crate::js::from_json(&author)?;
    let out = port::skill_author_label(author)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAuthorLabel")]
pub fn skill_author_label(author: String) -> Result<String, JsError> {
    skill_author_label_inner(author).map_err(|e| JsError::new(&e))
}

/// `skillVersionActionLabel`.
fn skill_version_action_label_inner(action: String) -> Result<String, String> {
    let action = crate::js::from_json(&action)?;
    let out = port::skill_version_action_label(action)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillVersionActionLabel")]
pub fn skill_version_action_label(action: String) -> Result<String, JsError> {
    skill_version_action_label_inner(action).map_err(|e| JsError::new(&e))
}

/// `isAgentSkillAuthor`.
fn is_agent_skill_author_inner(author: String) -> Result<bool, String> {
    let author = crate::js::from_json(&author)?;
    let out = port::is_agent_skill_author(author)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__isAgentSkillAuthor")]
pub fn is_agent_skill_author(author: String) -> Result<bool, JsError> {
    is_agent_skill_author_inner(author).map_err(|e| JsError::new(&e))
}

/// `skillAuthorFromActingAgent`.
fn skill_author_from_acting_agent_inner(acting_agent_id: Option<String>) -> Result<String, String> {
    let out = port::skill_author_from_acting_agent(acting_agent_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAuthorFromActingAgent")]
pub fn skill_author_from_acting_agent(acting_agent_id: Option<String>) -> Result<String, JsError> {
    skill_author_from_acting_agent_inner(acting_agent_id).map_err(|e| JsError::new(&e))
}

/// `runsWithoutLoadLabel`.
fn runs_without_load_label_inner(runs: f64) -> Result<String, String> {
    let out = port::runs_without_load_label(runs)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__runsWithoutLoadLabel")]
pub fn runs_without_load_label(runs: f64) -> Result<String, JsError> {
    runs_without_load_label_inner(runs).map_err(|e| JsError::new(&e))
}

/// `skillBodyOverLimit`.
fn skill_body_over_limit_inner(
    body: String,
    before: String,
    max_chars: f64,
) -> Result<bool, String> {
    let before = crate::js::from_json(&before)?;
    let out = port::skill_body_over_limit(body, before, max_chars)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillBodyOverLimit")]
pub fn skill_body_over_limit(
    body: String,
    before: String,
    max_chars: f64,
) -> Result<bool, JsError> {
    skill_body_over_limit_inner(body, before, max_chars).map_err(|e| JsError::new(&e))
}

/// `skillAgesAutomatically`.
fn skill_ages_automatically_inner(skill: String) -> Result<bool, String> {
    let skill = crate::js::from_json(&skill)?;
    let out = port::skill_ages_automatically(skill)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAgesAutomatically")]
pub fn skill_ages_automatically(skill: String) -> Result<bool, JsError> {
    skill_ages_automatically_inner(skill).map_err(|e| JsError::new(&e))
}

/// `skillState`.
fn skill_state_inner(skill: String, usage: String, ageing: String) -> Result<String, String> {
    let skill = crate::js::from_json(&skill)?;
    let usage = crate::js::from_json(&usage)?;
    let ageing = crate::js::from_json(&ageing)?;
    let out = port::skill_state(skill, usage, ageing)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillState")]
pub fn skill_state(skill: String, usage: String, ageing: String) -> Result<String, JsError> {
    skill_state_inner(skill, usage, ageing).map_err(|e| JsError::new(&e))
}

/// `skillDueForArchive`.
fn skill_due_for_archive_inner(
    skill: String,
    usage: String,
    ageing: String,
) -> Result<bool, String> {
    let skill = crate::js::from_json(&skill)?;
    let usage = crate::js::from_json(&usage)?;
    let ageing = crate::js::from_json(&ageing)?;
    let out = port::skill_due_for_archive(skill, usage, ageing)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillDueForArchive")]
pub fn skill_due_for_archive(
    skill: String,
    usage: String,
    ageing: String,
) -> Result<bool, JsError> {
    skill_due_for_archive_inner(skill, usage, ageing).map_err(|e| JsError::new(&e))
}

/// `readSkillDraft`.
fn read_skill_draft_inner(draft: String) -> Result<String, String> {
    let draft = crate::js::from_json(&draft)?;
    let out = port::read_skill_draft(draft)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_skills_rs__readSkillDraft")]
pub fn read_skill_draft(draft: String) -> Result<String, JsError> {
    read_skill_draft_inner(draft).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__rustAnythingWireOut")]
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

static S_SKILL_IN_RUN_SCOPE_0: wire::Schema = wire::Schema::Dyn;
static S_SKILL_IN_RUN_SCOPE_1: wire::Schema = wire::Schema::Dyn;
static S_SKILL_IN_RUN_SCOPE_OUT: wire::Schema = wire::Schema::Bool;

/// `skillInRunScope` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillInRunScopeWire")]
pub fn skill_in_run_scope_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scope: Value = wire::read_value(r, &S_SKILL_IN_RUN_SCOPE_0)?;
        let run: Value = wire::read_value(r, &S_SKILL_IN_RUN_SCOPE_1)?;
        let out = &port::skill_in_run_scope(scope, run)?;
        wire::write_value(w, out, &S_SKILL_IN_RUN_SCOPE_OUT)?;
        Ok(())
    })
}

static S_SKILLS_FOR_RUN_0: wire::Schema = wire::Schema::Dyn;
static S_SKILLS_FOR_RUN_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Obj(&[("scope", wire::Schema::Dyn)]));

/// `skillsForRun` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillsForRunWire")]
pub fn skills_for_run_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skills: Value = wire::read_value(r, &S_SKILLS_FOR_RUN_0)?;
        let run: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::skills_for_run(skills, run)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_SKILLS_FOR_RUN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_SKILL_AUTHOR_LABEL_0: wire::Schema = wire::Schema::Dyn;
static S_SKILL_AUTHOR_LABEL_OUT: wire::Schema = wire::Schema::Str16;

/// `skillAuthorLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAuthorLabelWire")]
pub fn skill_author_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let author: Value = wire::read_value(r, &S_SKILL_AUTHOR_LABEL_0)?;
        let out = &port::skill_author_label(author)?;
        wire::write_value(w, out, &S_SKILL_AUTHOR_LABEL_OUT)?;
        Ok(())
    })
}

static S_SKILL_VERSION_ACTION_LABEL_0: wire::Schema = wire::Schema::Dyn;
static S_SKILL_VERSION_ACTION_LABEL_OUT: wire::Schema = wire::Schema::Str16;

/// `skillVersionActionLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillVersionActionLabelWire")]
pub fn skill_version_action_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let action: Value = wire::read_value(r, &S_SKILL_VERSION_ACTION_LABEL_0)?;
        let out = &port::skill_version_action_label(action)?;
        wire::write_value(w, out, &S_SKILL_VERSION_ACTION_LABEL_OUT)?;
        Ok(())
    })
}

static S_IS_AGENT_SKILL_AUTHOR_0: wire::Schema = wire::Schema::Dyn;

/// `isAgentSkillAuthor` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__isAgentSkillAuthorWire")]
pub fn is_agent_skill_author_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let author: Value = wire::read_value(r, &S_IS_AGENT_SKILL_AUTHOR_0)?;
        let out = &port::is_agent_skill_author(author)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SKILL_AUTHOR_FROM_ACTING_AGENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `skillAuthorFromActingAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAuthorFromActingAgentWire")]
pub fn skill_author_from_acting_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let acting_agent_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::skill_author_from_acting_agent(acting_agent_id)?;
        wire::write_value(w, out, &S_SKILL_AUTHOR_FROM_ACTING_AGENT_OUT)?;
        Ok(())
    })
}

static S_SKILL_BODY_OVER_LIMIT_1: wire::Schema = wire::Schema::Dyn;

/// `skillBodyOverLimit` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillBodyOverLimitWire")]
pub fn skill_body_over_limit_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let body: String = r.string16()?;
        let before: Value = wire::read_value(r, &S_SKILL_BODY_OVER_LIMIT_1)?;
        let max_chars: f64 = r.f64()?;
        let out = &port::skill_body_over_limit(body, before, max_chars)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SKILL_AGES_AUTOMATICALLY_0: wire::Schema = wire::Schema::Dyn;

/// `skillAgesAutomatically` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillAgesAutomaticallyWire")]
pub fn skill_ages_automatically_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skill: Value = wire::read_value(r, &S_SKILL_AGES_AUTOMATICALLY_0)?;
        let out = &port::skill_ages_automatically(skill)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SKILL_STATE_0: wire::Schema = wire::Schema::Dyn;
static S_SKILL_STATE_1: wire::Schema = wire::Schema::Dyn;
static S_SKILL_STATE_2: wire::Schema = wire::Schema::Dyn;
static S_SKILL_STATE_OUT: wire::Schema = wire::Schema::Dyn;

/// `skillState` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillStateWire")]
pub fn skill_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skill: serde_json::Value = wire::read_value(r, &S_SKILL_STATE_0)?;
        let usage: serde_json::Value = wire::read_value(r, &S_SKILL_STATE_1)?;
        let ageing: serde_json::Value = wire::read_value(r, &S_SKILL_STATE_2)?;
        let out = &port::skill_state(skill, usage, ageing)?;
        wire::write_value(w, out, &S_SKILL_STATE_OUT)?;
        Ok(())
    })
}

static S_SKILL_DUE_FOR_ARCHIVE_0: wire::Schema = wire::Schema::Dyn;
static S_SKILL_DUE_FOR_ARCHIVE_1: wire::Schema = wire::Schema::Dyn;
static S_SKILL_DUE_FOR_ARCHIVE_2: wire::Schema = wire::Schema::Dyn;

/// `skillDueForArchive` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__skillDueForArchiveWire")]
pub fn skill_due_for_archive_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skill: serde_json::Value = wire::read_value(r, &S_SKILL_DUE_FOR_ARCHIVE_0)?;
        let usage: serde_json::Value = wire::read_value(r, &S_SKILL_DUE_FOR_ARCHIVE_1)?;
        let ageing: serde_json::Value = wire::read_value(r, &S_SKILL_DUE_FOR_ARCHIVE_2)?;
        let out = &port::skill_due_for_archive(skill, usage, ageing)?;
        w.bool(*out);
        Ok(())
    })
}

static S_READ_SKILL_DRAFT_0: wire::Schema = wire::Schema::Dyn;
static S_READ_SKILL_DRAFT_OUT: wire::Schema = wire::Schema::Dyn;

/// `readSkillDraft` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_skills_rs__readSkillDraftWire")]
pub fn read_skill_draft_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let draft: Value = wire::read_value(r, &S_READ_SKILL_DRAFT_0)?;
        let out = &port::read_skill_draft(draft)?;
        wire::write_value(w, out, &S_READ_SKILL_DRAFT_OUT)?;
        Ok(())
    })
}
