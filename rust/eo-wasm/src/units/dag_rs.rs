//! `packages/engine/src/dag.ts`: the bindings of rust/dag-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../dag-rs/src/port.rs"]
pub mod port;
#[path = "../../../dag-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `detectCycle`.
fn detect_cycle_inner(edges: String) -> Result<String, String> {
    let edges = crate::js::from_json(&edges)?;
    let out = port::detect_cycle(edges)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__detectCycle")]
pub fn detect_cycle(edges: String) -> Result<String, JsError> {
    detect_cycle_inner(edges).map_err(|e| JsError::new(&e))
}

/// `dependencyClosure`.
fn dependency_closure_inner(edges: String, item_id: String) -> Result<String, String> {
    let edges = crate::js::from_json(&edges)?;
    let item_id = crate::js::from_json(&item_id)?;
    let out = port::dependency_closure(edges, item_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__dependencyClosure")]
pub fn dependency_closure(edges: String, item_id: String) -> Result<String, JsError> {
    dependency_closure_inner(edges, item_id).map_err(|e| JsError::new(&e))
}

/// `formatCyclePath`.
fn format_cycle_path_inner(cycle: String) -> Result<String, String> {
    let cycle = crate::js::from_json(&cycle)?;
    let out = port::format_cycle_path(cycle)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__formatCyclePath")]
pub fn format_cycle_path(cycle: String) -> Result<String, JsError> {
    format_cycle_path_inner(cycle).map_err(|e| JsError::new(&e))
}

/// `wouldCreateCycle`.
fn would_create_cycle_inner(edges: String, candidate: String) -> Result<bool, String> {
    let edges = crate::js::from_json(&edges)?;
    let candidate = crate::js::from_json(&candidate)?;
    let out = port::would_create_cycle(edges, candidate)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "dag_rs__wouldCreateCycle")]
pub fn would_create_cycle(edges: String, candidate: String) -> Result<bool, JsError> {
    would_create_cycle_inner(edges, candidate).map_err(|e| JsError::new(&e))
}

/// `readySet`.
fn ready_set_inner(items: String, edges: String) -> Result<String, String> {
    let items = crate::js::from_json(&items)?;
    let edges = crate::js::from_json(&edges)?;
    let out = port::ready_set(items, edges)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__readySet")]
pub fn ready_set(items: String, edges: String) -> Result<String, JsError> {
    ready_set_inner(items, edges).map_err(|e| JsError::new(&e))
}

/// `topoOrder`.
fn topo_order_inner(items: String, edges: String) -> Result<String, String> {
    let items = crate::js::from_json(&items)?;
    let edges = crate::js::from_json(&edges)?;
    let out = port::topo_order(items, edges)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__topoOrder")]
pub fn topo_order(items: String, edges: String) -> Result<String, JsError> {
    topo_order_inner(items, edges).map_err(|e| JsError::new(&e))
}

/// `touchesOverlap`.
fn touches_overlap_inner(a: String, b: String) -> Result<bool, String> {
    let out = port::touches_overlap(a, b)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "dag_rs__touchesOverlap")]
pub fn touches_overlap(a: String, b: String) -> Result<bool, JsError> {
    touches_overlap_inner(a, b).map_err(|e| JsError::new(&e))
}

/// `touchesOf`.
fn touches_of_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::touches_of(item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__touchesOf")]
pub fn touches_of(item: String) -> Result<String, JsError> {
    touches_of_inner(item).map_err(|e| JsError::new(&e))
}

/// `deriveDepsFromTouches`.
fn derive_deps_from_touches_inner(stories: String) -> Result<String, String> {
    let stories = crate::js::from_json(&stories)?;
    let out = port::derive_deps_from_touches(stories)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "dag_rs__deriveDepsFromTouches")]
pub fn derive_deps_from_touches(stories: String) -> Result<String, JsError> {
    derive_deps_from_touches_inner(stories).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "dag_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "dag_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "dag_rs__rustAnythingWireOut")]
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

static S_DETECT_CYCLE_0: wire::Schema = wire::Schema::Dyn;
static S_DETECT_CYCLE_OUT: wire::Schema = wire::Schema::Dyn;

/// `detectCycle` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__detectCycleWire")]
pub fn detect_cycle_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let edges: Value = wire::read_value(r, &S_DETECT_CYCLE_0)?;
        let out = &port::detect_cycle(edges)?;
        wire::write_value(w, out, &S_DETECT_CYCLE_OUT)?;
        Ok(())
    })
}

static S_FORMAT_CYCLE_PATH_0: wire::Schema = wire::Schema::Dyn;
static S_FORMAT_CYCLE_PATH_OUT: wire::Schema = wire::Schema::Str16;

/// `formatCyclePath` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__formatCyclePathWire")]
pub fn format_cycle_path_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let cycle: Value = wire::read_value(r, &S_FORMAT_CYCLE_PATH_0)?;
        let out = &port::format_cycle_path(cycle)?;
        wire::write_value(w, out, &S_FORMAT_CYCLE_PATH_OUT)?;
        Ok(())
    })
}

static S_WOULD_CREATE_CYCLE_0: wire::Schema = wire::Schema::Dyn;
static S_WOULD_CREATE_CYCLE_1: wire::Schema = wire::Schema::Dyn;

/// `wouldCreateCycle` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__wouldCreateCycleWire")]
pub fn would_create_cycle_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let edges: Value = wire::read_value(r, &S_WOULD_CREATE_CYCLE_0)?;
        let candidate: Value = wire::read_value(r, &S_WOULD_CREATE_CYCLE_1)?;
        let out = &port::would_create_cycle(edges, candidate)?;
        w.bool(*out);
        Ok(())
    })
}

static S_READY_SET_0: wire::Schema = wire::Schema::Dyn;
static S_READY_SET_1: wire::Schema = wire::Schema::Dyn;
static S_READY_SET_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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

/// `readySet` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__readySetWire")]
pub fn ready_set_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let items: Value = wire::read_value(r, &S_READY_SET_0)?;
        let edges: Value = wire::read_value(r, &S_READY_SET_1)?;
        let out = &port::ready_set(items, edges)?;
        wire::write_value(w, out, &S_READY_SET_OUT)?;
        Ok(())
    })
}

static S_TOPO_ORDER_0: wire::Schema = wire::Schema::Dyn;
static S_TOPO_ORDER_1: wire::Schema = wire::Schema::Dyn;
static S_TOPO_ORDER_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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

/// `topoOrder` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__topoOrderWire")]
pub fn topo_order_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let items: Value = wire::read_value(r, &S_TOPO_ORDER_0)?;
        let edges: Value = wire::read_value(r, &S_TOPO_ORDER_1)?;
        let out = &port::topo_order(items, edges)?;
        wire::write_value(w, out, &S_TOPO_ORDER_OUT)?;
        Ok(())
    })
}

static S_TOUCHES_OF_0: wire::Schema = wire::Schema::Dyn;
static S_TOUCHES_OF_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `touchesOf` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__touchesOfWire")]
pub fn touches_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_TOUCHES_OF_0)?;
        let out = &port::touches_of(item)?;
        wire::write_value(w, out, &S_TOUCHES_OF_OUT)?;
        Ok(())
    })
}

static S_DERIVE_DEPS_FROM_TOUCHES_0: wire::Schema = wire::Schema::Dyn;
static S_DERIVE_DEPS_FROM_TOUCHES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("storyIndex", wire::Schema::Num),
    ("dependsOnIndex", wire::Schema::Num),
]));

/// `deriveDepsFromTouches` over the binary wire.
#[wasm_bindgen(js_name = "dag_rs__deriveDepsFromTouchesWire")]
pub fn derive_deps_from_touches_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stories: Value = wire::read_value(r, &S_DERIVE_DEPS_FROM_TOUCHES_0)?;
        let out = &port::derive_deps_from_touches(stories)?;
        wire::write_value(w, out, &S_DERIVE_DEPS_FROM_TOUCHES_OUT)?;
        Ok(())
    })
}
