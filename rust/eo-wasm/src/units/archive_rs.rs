//! `packages/engine/src/archive.ts`: the bindings of rust/archive-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../archive-rs/src/port.rs"]
pub mod port;
#[path = "../../../archive-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `archivableItems`.
fn archivable_items_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::archivable_items(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "archive_rs__archivableItems")]
pub fn archivable_items(input: String) -> Result<String, JsError> {
    archivable_items_inner(input).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "archive_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "archive_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "archive_rs__rustAnythingWireOut")]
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

static S_ARCHIVABLE_ITEMS_0: wire::Schema = wire::Schema::Dyn;
static S_ARCHIVABLE_ITEMS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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

/// `archivableItems` over the binary wire.
#[wasm_bindgen(js_name = "archive_rs__archivableItemsWire")]
pub fn archivable_items_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_ARCHIVABLE_ITEMS_0)?;
        let out = &port::archivable_items(input)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_ARCHIVABLE_ITEMS_OUT.inner())?;
        }
        Ok(())
    })
}
