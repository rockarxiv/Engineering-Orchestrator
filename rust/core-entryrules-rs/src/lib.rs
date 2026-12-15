//! JS bindings for `packages/core/src/entryRules.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `hasEntryValue`.
fn has_entry_value_inner(value: String) -> Result<bool, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::has_entry_value(value)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "hasEntryValue")]
pub fn has_entry_value(value: String) -> Result<bool, JsError> {
    has_entry_value_inner(value).map_err(|e| JsError::new(&e))
}

/// `entryRuleWords`.
fn entry_rule_words_inner(
    rule: String,
    kinds: String,
    module_names: String,
) -> Result<String, String> {
    let rule = crate::js::from_json(&rule)?;
    let kinds = crate::js::from_json(&kinds)?;
    let module_names = crate::js::from_json(&module_names)?;
    let out = port::entry_rule_words(rule, kinds, module_names)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "entryRuleWords")]
pub fn entry_rule_words(
    rule: String,
    kinds: String,
    module_names: String,
) -> Result<String, JsError> {
    entry_rule_words_inner(rule, kinds, module_names).map_err(|e| JsError::new(&e))
}

/// `entryRefusalSentence`.
fn entry_refusal_sentence_inner(
    pipeline_name: String,
    words: Vec<String>,
) -> Result<String, String> {
    let out = port::entry_refusal_sentence(pipeline_name, words)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "entryRefusalSentence")]
pub fn entry_refusal_sentence(
    pipeline_name: String,
    words: Vec<String>,
) -> Result<String, JsError> {
    entry_refusal_sentence_inner(pipeline_name, words).map_err(|e| JsError::new(&e))
}

/// `entryCheckManifestProblems`.
fn entry_check_manifest_problems_inner(manifest: String) -> Result<Vec<String>, String> {
    let manifest = crate::js::from_json(&manifest)?;
    let out = port::entry_check_manifest_problems(manifest)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "entryCheckManifestProblems")]
pub fn entry_check_manifest_problems(manifest: String) -> Result<Vec<String>, JsError> {
    entry_check_manifest_problems_inner(manifest).map_err(|e| JsError::new(&e))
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

static S_HAS_ENTRY_VALUE_0: wire::Schema = wire::Schema::Dyn;

/// `hasEntryValue` over the binary wire.
#[wasm_bindgen(js_name = "hasEntryValueWire")]
pub fn has_entry_value_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: Value = wire::read_value(r, &S_HAS_ENTRY_VALUE_0)?;
        let out = &port::has_entry_value(value)?;
        w.bool(*out);
        Ok(())
    })
}

static S_ENTRY_RULE_WORDS_0: wire::Schema = wire::Schema::Dyn;
static S_ENTRY_RULE_WORDS_OUT: wire::Schema = wire::Schema::Str16;

/// `entryRuleWords` over the binary wire.
#[wasm_bindgen(js_name = "entryRuleWordsWire")]
pub fn entry_rule_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rule: Value = wire::read_value(r, &S_ENTRY_RULE_WORDS_0)?;
        let kinds: Option<Value> = wire::read_dyn_opt(r)?;
        let module_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::entry_rule_words(rule, kinds, module_names)?;
        wire::write_value(w, out, &S_ENTRY_RULE_WORDS_OUT)?;
        Ok(())
    })
}

static S_ENTRY_CHECK_MANIFEST_PROBLEMS_0: wire::Schema = wire::Schema::Dyn;

/// `entryCheckManifestProblems` over the binary wire.
#[wasm_bindgen(js_name = "entryCheckManifestProblemsWire")]
pub fn entry_check_manifest_problems_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let manifest: Value = wire::read_value(r, &S_ENTRY_CHECK_MANIFEST_PROBLEMS_0)?;
        let out = &port::entry_check_manifest_problems(manifest)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}
