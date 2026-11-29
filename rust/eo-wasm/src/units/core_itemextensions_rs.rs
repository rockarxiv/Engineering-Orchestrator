//! `packages/core/src/itemExtensions.ts`: the bindings of rust/core-itemextensions-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-itemextensions-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-itemextensions-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `jiraStateOf`.
fn jira_state_of_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::jira_state_of(item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__jiraStateOf")]
pub fn jira_state_of(item: String) -> Result<String, JsError> {
    jira_state_of_inner(item).map_err(|e| JsError::new(&e))
}

/// `readJiraState`.
fn read_jira_state_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::read_jira_state(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__readJiraState")]
pub fn read_jira_state(data: String) -> Result<String, JsError> {
    read_jira_state_inner(data).map_err(|e| JsError::new(&e))
}

/// `isDefaultJiraState`.
fn is_default_jira_state_inner(state: String) -> Result<String, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::is_default_jira_state(state)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__isDefaultJiraState")]
pub fn is_default_jira_state(state: String) -> Result<String, JsError> {
    is_default_jira_state_inner(state).map_err(|e| JsError::new(&e))
}

/// `jiraExtension`.
fn jira_extension_inner(state: String) -> Result<String, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::jira_extension(state)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__jiraExtension")]
pub fn jira_extension(state: String) -> Result<String, JsError> {
    jira_extension_inner(state).map_err(|e| JsError::new(&e))
}

/// `gitStateOf`.
fn git_state_of_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::git_state_of(item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__gitStateOf")]
pub fn git_state_of(item: String) -> Result<String, JsError> {
    git_state_of_inner(item).map_err(|e| JsError::new(&e))
}

/// `readGitState`.
fn read_git_state_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::read_git_state(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__readGitState")]
pub fn read_git_state(data: String) -> Result<String, JsError> {
    read_git_state_inner(data).map_err(|e| JsError::new(&e))
}

/// `isDefaultGitState`.
fn is_default_git_state_inner(state: String) -> Result<bool, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::is_default_git_state(state)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__isDefaultGitState")]
pub fn is_default_git_state(state: String) -> Result<bool, JsError> {
    is_default_git_state_inner(state).map_err(|e| JsError::new(&e))
}

/// `branchInGit`.
fn branch_in_git_inner(state: String) -> Result<String, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::branch_in_git(state)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__branchInGit")]
pub fn branch_in_git(state: String) -> Result<String, JsError> {
    branch_in_git_inner(state).map_err(|e| JsError::new(&e))
}

/// `namedBranchOf`.
fn named_branch_of_inner(state: String) -> Result<String, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::named_branch_of(state)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__namedBranchOf")]
pub fn named_branch_of(state: String) -> Result<String, JsError> {
    named_branch_of_inner(state).map_err(|e| JsError::new(&e))
}

/// `gitExtension`.
fn git_extension_inner(state: String) -> Result<String, String> {
    let state = crate::js::from_json(&state)?;
    let out = port::git_extension(state)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__gitExtension")]
pub fn git_extension(state: String) -> Result<String, JsError> {
    git_extension_inner(state).map_err(|e| JsError::new(&e))
}

/// `branchNameProblem`.
fn branch_name_problem_inner(name: String) -> Result<String, String> {
    let out = port::branch_name_problem(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__branchNameProblem")]
pub fn branch_name_problem(name: String) -> Result<String, JsError> {
    branch_name_problem_inner(name).map_err(|e| JsError::new(&e))
}

/// `referenceProblem`.
fn reference_problem_inner(value: String) -> Result<String, String> {
    let out = port::reference_problem(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__referenceProblem")]
pub fn reference_problem(value: String) -> Result<String, JsError> {
    reference_problem_inner(value).map_err(|e| JsError::new(&e))
}

/// `effectiveReference`.
fn effective_reference_inner(item: String, parent: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let parent = crate::js::from_json(&parent)?;
    let out = port::effective_reference(item, parent)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__effectiveReference")]
pub fn effective_reference(item: String, parent: String) -> Result<String, JsError> {
    effective_reference_inner(item, parent).map_err(|e| JsError::new(&e))
}

/// `effectiveReviewers`.
fn effective_reviewers_inner(
    item: String,
    parent: String,
    repository_default: String,
) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let parent = crate::js::from_json(&parent)?;
    let repository_default = crate::js::from_json(&repository_default)?;
    let out = port::effective_reviewers(item, parent, repository_default)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemextensions_rs__effectiveReviewers")]
pub fn effective_reviewers(
    item: String,
    parent: String,
    repository_default: String,
) -> Result<String, JsError> {
    effective_reviewers_inner(item, parent, repository_default).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_itemextensions_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_itemextensions_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_itemextensions_rs__rustAnythingWireOut")]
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

static S_JIRA_STATE_OF_0: wire::Schema = wire::Schema::Dyn;
static S_JIRA_STATE_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `jiraStateOf` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__jiraStateOfWire")]
pub fn jira_state_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_JIRA_STATE_OF_0)?;
        let out = &port::jira_state_of(item)?;
        wire::write_value(w, out, &S_JIRA_STATE_OF_OUT)?;
        Ok(())
    })
}

static S_READ_JIRA_STATE_0: wire::Schema = wire::Schema::Dyn;
static S_READ_JIRA_STATE_OUT: wire::Schema = wire::Schema::Dyn;

/// `readJiraState` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__readJiraStateWire")]
pub fn read_jira_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_READ_JIRA_STATE_0)?;
        let out = &port::read_jira_state(data)?;
        wire::write_value(w, out, &S_READ_JIRA_STATE_OUT)?;
        Ok(())
    })
}

static S_IS_DEFAULT_JIRA_STATE_0: wire::Schema = wire::Schema::Dyn;
static S_IS_DEFAULT_JIRA_STATE_OUT: wire::Schema = wire::Schema::Bool;

/// `isDefaultJiraState` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__isDefaultJiraStateWire")]
pub fn is_default_jira_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Value = wire::read_value(r, &S_IS_DEFAULT_JIRA_STATE_0)?;
        let out = &port::is_default_jira_state(state)?;
        wire::write_value(w, out, &S_IS_DEFAULT_JIRA_STATE_OUT)?;
        Ok(())
    })
}

static S_JIRA_EXTENSION_OUT: wire::Schema = wire::Schema::Dyn;

/// `jiraExtension` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__jiraExtensionWire")]
pub fn jira_extension_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::jira_extension(state)?;
        wire::write_value(w, out, &S_JIRA_EXTENSION_OUT)?;
        Ok(())
    })
}

static S_GIT_STATE_OF_0: wire::Schema = wire::Schema::Dyn;
static S_GIT_STATE_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `gitStateOf` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__gitStateOfWire")]
pub fn git_state_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_GIT_STATE_OF_0)?;
        let out = &port::git_state_of(item)?;
        wire::write_value(w, out, &S_GIT_STATE_OF_OUT)?;
        Ok(())
    })
}

static S_READ_GIT_STATE_0: wire::Schema = wire::Schema::Dyn;
static S_READ_GIT_STATE_OUT: wire::Schema = wire::Schema::Dyn;

/// `readGitState` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__readGitStateWire")]
pub fn read_git_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_READ_GIT_STATE_0)?;
        let out = &port::read_git_state(data)?;
        wire::write_value(w, out, &S_READ_GIT_STATE_OUT)?;
        Ok(())
    })
}

static S_IS_DEFAULT_GIT_STATE_0: wire::Schema = wire::Schema::Dyn;

/// `isDefaultGitState` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__isDefaultGitStateWire")]
pub fn is_default_git_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Value = wire::read_value(r, &S_IS_DEFAULT_GIT_STATE_0)?;
        let out = &port::is_default_git_state(state)?;
        w.bool(*out);
        Ok(())
    })
}

static S_BRANCH_IN_GIT_0: wire::Schema = wire::Schema::Dyn;
static S_BRANCH_IN_GIT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `branchInGit` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__branchInGitWire")]
pub fn branch_in_git_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Value = wire::read_value(r, &S_BRANCH_IN_GIT_0)?;
        let out = &port::branch_in_git(state)?;
        wire::write_value(w, out, &S_BRANCH_IN_GIT_OUT)?;
        Ok(())
    })
}

static S_NAMED_BRANCH_OF_0: wire::Schema = wire::Schema::Dyn;
static S_NAMED_BRANCH_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `namedBranchOf` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__namedBranchOfWire")]
pub fn named_branch_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Value = wire::read_value(r, &S_NAMED_BRANCH_OF_0)?;
        let out = &port::named_branch_of(state)?;
        wire::write_value(w, out, &S_NAMED_BRANCH_OF_OUT)?;
        Ok(())
    })
}

static S_GIT_EXTENSION_OUT: wire::Schema = wire::Schema::Dyn;

/// `gitExtension` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__gitExtensionWire")]
pub fn git_extension_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let state: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::git_extension(state)?;
        wire::write_value(w, out, &S_GIT_EXTENSION_OUT)?;
        Ok(())
    })
}

static S_BRANCH_NAME_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `branchNameProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__branchNameProblemWire")]
pub fn branch_name_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::branch_name_problem(name)?;
        wire::write_value(w, out, &S_BRANCH_NAME_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_REFERENCE_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `referenceProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__referenceProblemWire")]
pub fn reference_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: String = r.string16()?;
        let out = &port::reference_problem(value)?;
        wire::write_value(w, out, &S_REFERENCE_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_EFFECTIVE_REFERENCE_0: wire::Schema = wire::Schema::Dyn;
static S_EFFECTIVE_REFERENCE_OUT: wire::Schema = wire::Schema::Dyn;

/// `effectiveReference` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__effectiveReferenceWire")]
pub fn effective_reference_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_EFFECTIVE_REFERENCE_0)?;
        let parent: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::effective_reference(item, parent)?;
        wire::write_value(w, out, &S_EFFECTIVE_REFERENCE_OUT)?;
        Ok(())
    })
}

static S_EFFECTIVE_REVIEWERS_0: wire::Schema = wire::Schema::Dyn;
static S_EFFECTIVE_REVIEWERS_2: wire::Schema = wire::Schema::Dyn;
static S_EFFECTIVE_REVIEWERS_OUT: wire::Schema = wire::Schema::Dyn;

/// `effectiveReviewers` over the binary wire.
#[wasm_bindgen(js_name = "core_itemextensions_rs__effectiveReviewersWire")]
pub fn effective_reviewers_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_EFFECTIVE_REVIEWERS_0)?;
        let parent: Option<Value> = wire::read_dyn_opt(r)?;
        let repository_default: Value = wire::read_value(r, &S_EFFECTIVE_REVIEWERS_2)?;
        let out = &port::effective_reviewers(item, parent, repository_default)?;
        wire::write_value(w, out, &S_EFFECTIVE_REVIEWERS_OUT)?;
        Ok(())
    })
}
