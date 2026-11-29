//! `packages/core/src/schemas/refine.ts`: the bindings of rust/core-schemas-refine-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-refine-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_refine_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `refineChildren`.
fn refine_children_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::refine_children(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_refine_rs__refineChildren")]
pub fn refine_children(value: String) -> Result<String, JsError> {
    refine_children_inner(value).map_err(|e| JsError::new(&e))
}

/// `childSpec`.
fn child_spec_inner(shape: String, child: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let child = crate::js::from_json(&child)?;
    let out = port::child_spec(shape, child)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_refine_rs__childSpec")]
pub fn child_spec(shape: String, child: String) -> Result<String, JsError> {
    child_spec_inner(shape, child).map_err(|e| JsError::new(&e))
}

/// `childrenFromStories`.
fn children_from_stories_inner(stories: String) -> Result<String, String> {
    let stories = crate::js::from_json(&stories)?;
    let out = port::children_from_stories(stories)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_refine_rs__childrenFromStories")]
pub fn children_from_stories(stories: String) -> Result<String, JsError> {
    children_from_stories_inner(stories).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__rustAnythingWireOut")]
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

static S_REFINE_CHILDREN_0: wire::Schema = wire::Schema::Dyn;
static S_REFINE_CHILDREN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("type", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("title", wire::Schema::Str16),
    ("body", wire::Schema::Str16),
    ("repository", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("depends_on", wire::Schema::List(&wire::Schema::Dyn)),
    ("touches", wire::Schema::List(&wire::Schema::Str16)),
    ("spec", wire::Schema::Map16(&wire::Schema::Dyn)),
    ("baseBranch", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("existingBranch", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("priority", wire::Schema::OptJs(&wire::Schema::Num)),
]));

/// `refineChildren` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__refineChildrenWire")]
pub fn refine_children_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: Value = wire::read_value(r, &S_REFINE_CHILDREN_0)?;
        let out = &port::refine_children(value)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_REFINE_CHILDREN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_CHILD_SPEC_0: wire::Schema = wire::Schema::Dyn;
static S_CHILD_SPEC_1: wire::Schema = wire::Schema::Dyn;
static S_CHILD_SPEC_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `childSpec` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__childSpecWire")]
pub fn child_spec_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: Value = wire::read_value(r, &S_CHILD_SPEC_0)?;
        let child: Value = wire::read_value(r, &S_CHILD_SPEC_1)?;
        let out = &port::child_spec(shape, child)?;
        wire::write_value(w, out, &S_CHILD_SPEC_OUT)?;
        Ok(())
    })
}

static S_CHILDREN_FROM_STORIES_0: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);
static S_CHILDREN_FROM_STORIES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("type", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("title", wire::Schema::Str16),
    ("body", wire::Schema::Str16),
    ("repository", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("depends_on", wire::Schema::List(&wire::Schema::Dyn)),
    ("touches", wire::Schema::List(&wire::Schema::Str16)),
    ("spec", wire::Schema::Map16(&wire::Schema::Dyn)),
    ("baseBranch", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("existingBranch", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("priority", wire::Schema::OptJs(&wire::Schema::Num)),
]));

/// `childrenFromStories` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_refine_rs__childrenFromStoriesWire")]
pub fn children_from_stories_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stories: Vec<Value> =
            r.list(|r| wire::read_value(r, S_CHILDREN_FROM_STORIES_0.inner()))?;
        let out = &port::children_from_stories(stories)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_CHILDREN_FROM_STORIES_OUT.inner())?;
        }
        Ok(())
    })
}
