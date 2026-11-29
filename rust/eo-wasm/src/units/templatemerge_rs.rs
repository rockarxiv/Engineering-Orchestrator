//! `packages/engine/src/templateMerge.ts`: the bindings of rust/templatemerge-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../templatemerge-rs/src/port.rs"]
pub mod port;
#[path = "../../../templatemerge-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `classifyKey`.
fn classify_key_inner(base: String, current: String, template: String) -> Result<String, String> {
    let base = crate::js::from_json(&base)?;
    let current = crate::js::from_json(&current)?;
    let template = crate::js::from_json(&template)?;
    let out = port::classify_key(base, current, template)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "templatemerge_rs__classifyKey")]
pub fn classify_key(base: String, current: String, template: String) -> Result<String, JsError> {
    classify_key_inner(base, current, template).map_err(|e| JsError::new(&e))
}

/// `compareThreeWay`.
fn compare_three_way_inner(
    base: String,
    current: String,
    template: String,
) -> Result<String, String> {
    let base = crate::js::from_json(&base)?;
    let current = crate::js::from_json(&current)?;
    let template = crate::js::from_json(&template)?;
    let out = port::compare_three_way(base, current, template)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "templatemerge_rs__compareThreeWay")]
pub fn compare_three_way(
    base: String,
    current: String,
    template: String,
) -> Result<String, JsError> {
    compare_three_way_inner(base, current, template).map_err(|e| JsError::new(&e))
}

/// `mergeThreeWay`.
fn merge_three_way_inner(
    base: String,
    current: String,
    template: String,
) -> Result<String, String> {
    let base = crate::js::from_json(&base)?;
    let current = crate::js::from_json(&current)?;
    let template = crate::js::from_json(&template)?;
    let out = port::merge_three_way(base, current, template)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "templatemerge_rs__mergeThreeWay")]
pub fn merge_three_way(base: String, current: String, template: String) -> Result<String, JsError> {
    merge_three_way_inner(base, current, template).map_err(|e| JsError::new(&e))
}

/// `describeUpdateKey`.
fn describe_update_key_inner(key: String) -> Result<String, String> {
    let key = crate::js::from_json(&key)?;
    let out = port::describe_update_key(key)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "templatemerge_rs__describeUpdateKey")]
pub fn describe_update_key(key: String) -> Result<String, JsError> {
    describe_update_key_inner(key).map_err(|e| JsError::new(&e))
}

/// `sameValue`.
fn same_value_inner(a: String, b: String) -> Result<bool, String> {
    let a = crate::js::from_json(&a)?;
    let b = crate::js::from_json(&b)?;
    let out = port::same_value(a, b)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "templatemerge_rs__sameValue")]
pub fn same_value(a: String, b: String) -> Result<bool, JsError> {
    same_value_inner(a, b).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "templatemerge_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "templatemerge_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "templatemerge_rs__rustAnythingWireOut")]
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

static S_CLASSIFY_KEY_0: wire::Schema = wire::Schema::Dyn;
static S_CLASSIFY_KEY_1: wire::Schema = wire::Schema::Dyn;
static S_CLASSIFY_KEY_2: wire::Schema = wire::Schema::Dyn;
static S_CLASSIFY_KEY_OUT: wire::Schema = wire::Schema::Dyn;

/// `classifyKey` over the binary wire.
#[wasm_bindgen(js_name = "templatemerge_rs__classifyKeyWire")]
pub fn classify_key_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let base: serde_json::Value = wire::read_value(r, &S_CLASSIFY_KEY_0)?;
        let current: serde_json::Value = wire::read_value(r, &S_CLASSIFY_KEY_1)?;
        let template: serde_json::Value = wire::read_value(r, &S_CLASSIFY_KEY_2)?;
        let out = &port::classify_key(base, current, template)?;
        wire::write_value(w, out, &S_CLASSIFY_KEY_OUT)?;
        Ok(())
    })
}

static S_COMPARE_THREE_WAY_0: wire::Schema = wire::Schema::Dyn;
static S_COMPARE_THREE_WAY_1: wire::Schema = wire::Schema::Dyn;
static S_COMPARE_THREE_WAY_2: wire::Schema = wire::Schema::Dyn;
static S_COMPARE_THREE_WAY_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "changes",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Dyn),
            ("outcome", wire::Schema::Str16),
            ("base", wire::Schema::Dyn),
            ("current", wire::Schema::Dyn),
            ("template", wire::Schema::Dyn),
        ])),
    ),
    (
        "conflicts",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Dyn),
            ("outcome", wire::Schema::Str16),
            ("base", wire::Schema::Dyn),
            ("current", wire::Schema::Dyn),
            ("template", wire::Schema::Dyn),
        ])),
    ),
]);

/// `compareThreeWay` over the binary wire.
#[wasm_bindgen(js_name = "templatemerge_rs__compareThreeWayWire")]
pub fn compare_three_way_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let base: serde_json::Value = wire::read_value(r, &S_COMPARE_THREE_WAY_0)?;
        let current: serde_json::Value = wire::read_value(r, &S_COMPARE_THREE_WAY_1)?;
        let template: serde_json::Value = wire::read_value(r, &S_COMPARE_THREE_WAY_2)?;
        let out = &port::compare_three_way(base, current, template)?;
        wire::write_value(w, out, &S_COMPARE_THREE_WAY_OUT)?;
        Ok(())
    })
}

static S_MERGE_THREE_WAY_0: wire::Schema = wire::Schema::Dyn;
static S_MERGE_THREE_WAY_1: wire::Schema = wire::Schema::Dyn;
static S_MERGE_THREE_WAY_2: wire::Schema = wire::Schema::Dyn;
static S_MERGE_THREE_WAY_OUT: wire::Schema = wire::Schema::Dyn;

/// `mergeThreeWay` over the binary wire.
#[wasm_bindgen(js_name = "templatemerge_rs__mergeThreeWayWire")]
pub fn merge_three_way_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let base: serde_json::Value = wire::read_value(r, &S_MERGE_THREE_WAY_0)?;
        let current: serde_json::Value = wire::read_value(r, &S_MERGE_THREE_WAY_1)?;
        let template: serde_json::Value = wire::read_value(r, &S_MERGE_THREE_WAY_2)?;
        let out = &port::merge_three_way(base, current, template)?;
        wire::write_value(w, out, &S_MERGE_THREE_WAY_OUT)?;
        Ok(())
    })
}

static S_DESCRIBE_UPDATE_KEY_0: wire::Schema = wire::Schema::Dyn;

/// `describeUpdateKey` over the binary wire.
#[wasm_bindgen(js_name = "templatemerge_rs__describeUpdateKeyWire")]
pub fn describe_update_key_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let key: serde_json::Value = wire::read_value(r, &S_DESCRIBE_UPDATE_KEY_0)?;
        let out = &port::describe_update_key(key)?;
        w.string16(out);
        Ok(())
    })
}

static S_SAME_VALUE_0: wire::Schema = wire::Schema::Dyn;
static S_SAME_VALUE_1: wire::Schema = wire::Schema::Dyn;

/// `sameValue` over the binary wire.
#[wasm_bindgen(js_name = "templatemerge_rs__sameValueWire")]
pub fn same_value_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let a: serde_json::Value = wire::read_value(r, &S_SAME_VALUE_0)?;
        let b: serde_json::Value = wire::read_value(r, &S_SAME_VALUE_1)?;
        let out = &port::same_value(a, b)?;
        w.bool(*out);
        Ok(())
    })
}
