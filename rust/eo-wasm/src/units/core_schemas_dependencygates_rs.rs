//! `packages/core/src/schemas/dependencyGates.ts`: the bindings of rust/core-schemas-dependencygates-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-dependencygates-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_dependencygates_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `dependencyOnItem`.
fn dependency_on_item_inner(entry: String) -> Result<String, String> {
    let entry = crate::js::from_json(&entry)?;
    let out = port::dependency_on_item(entry)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__dependencyOnItem")]
pub fn dependency_on_item(entry: String) -> Result<String, JsError> {
    dependency_on_item_inner(entry).map_err(|e| JsError::new(&e))
}

/// `dependencyOnStory`.
fn dependency_on_story_inner(entry: String) -> Result<String, String> {
    let entry = crate::js::from_json(&entry)?;
    let out = port::dependency_on_story(entry)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__dependencyOnStory")]
pub fn dependency_on_story(entry: String) -> Result<String, JsError> {
    dependency_on_story_inner(entry).map_err(|e| JsError::new(&e))
}

/// `gateInWords`.
fn gate_in_words_inner(
    dependency_key: String,
    wait: String,
    step_name: Option<String>,
) -> Result<String, String> {
    let wait = crate::js::from_json(&wait)?;
    let out = port::gate_in_words(dependency_key, wait, step_name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__gateInWords")]
pub fn gate_in_words(
    dependency_key: String,
    wait: String,
    step_name: Option<String>,
) -> Result<String, JsError> {
    gate_in_words_inner(dependency_key, wait, step_name).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__rustAnythingWireOut")]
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

static S_DEPENDENCY_ON_ITEM_0: wire::Schema = wire::Schema::Dyn;
static S_DEPENDENCY_ON_ITEM_OUT: wire::Schema = wire::Schema::Obj(&[
    ("reference", wire::Schema::Str16),
    (
        "gate",
        wire::Schema::Obj(&[
            ("wait", wire::Schema::Dyn),
            ("step", wire::Schema::OptJs(&wire::Schema::Str16)),
        ]),
    ),
]);

/// `dependencyOnItem` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__dependencyOnItemWire")]
pub fn dependency_on_item_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entry: serde_json::Value = wire::read_value(r, &S_DEPENDENCY_ON_ITEM_0)?;
        let out = &port::dependency_on_item(entry)?;
        wire::write_value(w, out, &S_DEPENDENCY_ON_ITEM_OUT)?;
        Ok(())
    })
}

static S_DEPENDENCY_ON_STORY_0: wire::Schema = wire::Schema::Dyn;
static S_DEPENDENCY_ON_STORY_OUT: wire::Schema = wire::Schema::Obj(&[
    ("story", wire::Schema::Num),
    (
        "gate",
        wire::Schema::Obj(&[
            ("wait", wire::Schema::Dyn),
            ("step", wire::Schema::OptJs(&wire::Schema::Str16)),
        ]),
    ),
]);

/// `dependencyOnStory` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__dependencyOnStoryWire")]
pub fn dependency_on_story_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entry: serde_json::Value = wire::read_value(r, &S_DEPENDENCY_ON_STORY_0)?;
        let out = &port::dependency_on_story(entry)?;
        wire::write_value(w, out, &S_DEPENDENCY_ON_STORY_OUT)?;
        Ok(())
    })
}

static S_GATE_IN_WORDS_1: wire::Schema = wire::Schema::Dyn;

/// `gateInWords` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_dependencygates_rs__gateInWordsWire")]
pub fn gate_in_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let dependency_key: String = r.string16()?;
        let wait: serde_json::Value = wire::read_value(r, &S_GATE_IN_WORDS_1)?;
        let step_name: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::gate_in_words(dependency_key, wait, step_name)?;
        w.string16(out);
        Ok(())
    })
}
