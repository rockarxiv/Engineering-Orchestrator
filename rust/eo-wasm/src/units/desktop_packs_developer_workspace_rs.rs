//! `apps/desktop/src/main/packs/developer/workspace/`: the bindings of rust/desktop-packs-developer-workspace-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-packs-developer-workspace-rs/src/port.rs"]
pub mod port;
#[path = "desktop_packs_developer_workspace_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `stacksOn`.
fn stacks_on_inner(item: String, dependency: String, wait: String) -> Result<bool, String> {
    let item = crate::js::from_json(&item)?;
    let dependency = crate::js::from_json(&dependency)?;
    let wait = crate::js::from_json(&wait)?;
    let out = port::stacks_on(item, dependency, wait)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__stacksOn")]
pub fn stacks_on(item: String, dependency: String, wait: String) -> Result<bool, JsError> {
    stacks_on_inner(item, dependency, wait).map_err(|e| JsError::new(&e))
}

/// `resolveStackTarget`.
fn resolve_stack_target_inner(
    item: String,
    dependencies: String,
    answer: String,
) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let dependencies = crate::js::from_json(&dependencies)?;
    let answer = crate::js::from_json(&answer)?;
    let out = port::resolve_stack_target(item, dependencies, answer)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__resolveStackTarget")]
pub fn resolve_stack_target(
    item: String,
    dependencies: String,
    answer: String,
) -> Result<String, JsError> {
    resolve_stack_target_inner(item, dependencies, answer).map_err(|e| JsError::new(&e))
}

/// `readStackAnswer`.
fn read_stack_answer_inner(text: String, choices: String) -> Result<String, String> {
    let choices = crate::js::from_json(&choices)?;
    let out = port::read_stack_answer(text, choices)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__readStackAnswer")]
pub fn read_stack_answer(text: String, choices: String) -> Result<String, JsError> {
    read_stack_answer_inner(text, choices).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__rustAnythingWireOut")]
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

static S_STACKS_ON_0: wire::Schema = wire::Schema::Dyn;
static S_STACKS_ON_1: wire::Schema = wire::Schema::Dyn;

/// `stacksOn` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__stacksOnWire")]
pub fn stacks_on_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_STACKS_ON_0)?;
        let dependency: Value = wire::read_value(r, &S_STACKS_ON_1)?;
        let wait: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::stacks_on(item, dependency, wait)?;
        w.bool(*out);
        Ok(())
    })
}

static S_RESOLVE_STACK_TARGET_0: wire::Schema = wire::Schema::Dyn;
static S_RESOLVE_STACK_TARGET_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    (
        "item",
        wire::Schema::Obj(&[
            ("id", wire::Schema::Str16),
            ("key", wire::Schema::Str16),
            ("typeId", wire::Schema::Str16),
            ("type", wire::Schema::Str16),
            ("typeLabel", wire::Schema::Str16),
            ("container", wire::Schema::Bool),
            ("parentId", wire::Schema::Dyn),
            ("workspaceId", wire::Schema::Dyn),
            ("projectId", wire::Schema::Dyn),
            ("title", wire::Schema::Str16),
            ("body", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("spec", wire::Schema::Dyn),
            ("pipelineId", wire::Schema::Dyn),
            ("stepId", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "pipelineVersionId",
                wire::Schema::OptJs(&wire::Schema::Str16),
            ),
            ("priority", wire::Schema::Num),
            ("extensions", wire::Schema::Dyn),
            ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
            ("heldAt", wire::Schema::OptJs(&wire::Schema::Num)),
            ("previewAt", wire::Schema::OptJs(&wire::Schema::Num)),
            ("trialAt", wire::Schema::OptJs(&wire::Schema::Num)),
            ("createdBy", wire::Schema::Dyn),
            ("assigneeId", wire::Schema::Dyn),
            ("createdAt", wire::Schema::Num),
            ("updatedAt", wire::Schema::Num),
        ]),
    ),
    ("branch", wire::Schema::Str16),
    ("mergeState", wire::Schema::Str16),
    (
        "dependsOn",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("wait", wire::Schema::Dyn),
]));
static S_RESOLVE_STACK_TARGET_OUT: wire::Schema = wire::Schema::Dyn;

/// `resolveStackTarget` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__resolveStackTargetWire")]
pub fn resolve_stack_target_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_RESOLVE_STACK_TARGET_0)?;
        let dependencies: Vec<Value> =
            r.list(|r| wire::read_value(r, S_RESOLVE_STACK_TARGET_1.inner()))?;
        let answer: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::resolve_stack_target(item, dependencies, answer)?;
        wire::write_value(w, out, &S_RESOLVE_STACK_TARGET_OUT)?;
        Ok(())
    })
}

static S_READ_STACK_ANSWER_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("key", wire::Schema::Str16),
    ("typeId", wire::Schema::Str16),
    ("type", wire::Schema::Str16),
    ("typeLabel", wire::Schema::Str16),
    ("container", wire::Schema::Bool),
    ("parentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("workspaceId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("projectId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("title", wire::Schema::Str16),
    ("body", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "spec",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    ("pipelineId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("stepId", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "pipelineVersionId",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    ("priority", wire::Schema::Num),
    ("extensions", wire::Schema::Dyn),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("heldAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("previewAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("trialAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("createdBy", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("assigneeId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("createdAt", wire::Schema::Num),
    ("updatedAt", wire::Schema::Num),
]));
static S_READ_STACK_ANSWER_OUT: wire::Schema = wire::Schema::Dyn;

/// `readStackAnswer` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_workspace_rs__readStackAnswerWire")]
pub fn read_stack_answer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let choices: Vec<Value> = r.list(|r| wire::read_value(r, S_READ_STACK_ANSWER_1.inner()))?;
        let out = &port::read_stack_answer(text, choices)?;
        wire::write_value(w, out, &S_READ_STACK_ANSWER_OUT)?;
        Ok(())
    })
}
