//! `packages/core/src/pipelineVersions.ts`: the bindings of rust/core-pipelineversions-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-pipelineversions-rs/src/port.rs"]
pub mod port;
#[path = "core_pipelineversions_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `versionLabel`.
fn version_label_inner(number: f64) -> Result<String, String> {
    let out = port::version_label(number)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__versionLabel")]
pub fn version_label(number: f64) -> Result<String, JsError> {
    version_label_inner(number).map_err(|e| JsError::new(&e))
}

/// `moduleUpdateAuthor`.
fn module_update_author_inner(slug: String, number: f64) -> Result<String, String> {
    let out = port::module_update_author(slug, number)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__moduleUpdateAuthor")]
pub fn module_update_author(slug: String, number: f64) -> Result<String, JsError> {
    module_update_author_inner(slug, number).map_err(|e| JsError::new(&e))
}

/// `moduleUpdateOfAuthor`.
fn module_update_of_author_inner(created_by: String) -> Result<String, String> {
    let created_by = crate::js::from_json(&created_by)?;
    let out = port::module_update_of_author(created_by)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__moduleUpdateOfAuthor")]
pub fn module_update_of_author(created_by: String) -> Result<String, JsError> {
    module_update_of_author_inner(created_by).map_err(|e| JsError::new(&e))
}

/// `pipelineUpdatedBanner`.
fn pipeline_updated_banner_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::pipeline_updated_banner(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__pipelineUpdatedBanner")]
pub fn pipeline_updated_banner(input: String) -> Result<String, JsError> {
    pipeline_updated_banner_inner(input).map_err(|e| JsError::new(&e))
}

/// `ghostColumnLabel`.
fn ghost_column_label_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::ghost_column_label(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__ghostColumnLabel")]
pub fn ghost_column_label(input: String) -> Result<String, JsError> {
    ghost_column_label_inner(input).map_err(|e| JsError::new(&e))
}

/// `stepNotInVersionMessage`.
fn step_not_in_version_message_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::step_not_in_version_message(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__stepNotInVersionMessage")]
pub fn step_not_in_version_message(input: String) -> Result<String, JsError> {
    step_not_in_version_message_inner(input).map_err(|e| JsError::new(&e))
}

/// `shownEntryRules`.
fn shown_entry_rules_inner(rules: String, module_names: String) -> Result<String, String> {
    let rules = crate::js::from_json(&rules)?;
    let module_names = crate::js::from_json(&module_names)?;
    let out = port::shown_entry_rules(rules, module_names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__shownEntryRules")]
pub fn shown_entry_rules(rules: String, module_names: String) -> Result<String, JsError> {
    shown_entry_rules_inner(rules, module_names).map_err(|e| JsError::new(&e))
}

/// `shownEntryRule`.
fn shown_entry_rule_inner(
    rule: String,
    module_names: String,
    kinds: String,
) -> Result<String, String> {
    let rule = crate::js::from_json(&rule)?;
    let module_names = crate::js::from_json(&module_names)?;
    let kinds = crate::js::from_json(&kinds)?;
    let out = port::shown_entry_rule(rule, module_names, kinds)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__shownEntryRule")]
pub fn shown_entry_rule(
    rule: String,
    module_names: String,
    kinds: String,
) -> Result<String, JsError> {
    shown_entry_rule_inner(rule, module_names, kinds).map_err(|e| JsError::new(&e))
}

/// `diffVersions`.
fn diff_versions_inner(
    from: String,
    to: String,
    module_names: String,
    agent_names: String,
) -> Result<String, String> {
    let from = crate::js::from_json(&from)?;
    let to = crate::js::from_json(&to)?;
    let module_names = crate::js::from_json(&module_names)?;
    let agent_names = crate::js::from_json(&agent_names)?;
    let out = port::diff_versions(from, to, module_names, agent_names)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_pipelineversions_rs__diffVersions")]
pub fn diff_versions(
    from: String,
    to: String,
    module_names: String,
    agent_names: String,
) -> Result<String, JsError> {
    diff_versions_inner(from, to, module_names, agent_names).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__rustAnythingWireOut")]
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

static S_MODULE_UPDATE_OF_AUTHOR_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_UPDATE_OF_AUTHOR_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("slug", wire::Schema::Str16),
    ("version", wire::Schema::OptJs(&wire::Schema::Num)),
]));

/// `moduleUpdateOfAuthor` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__moduleUpdateOfAuthorWire")]
pub fn module_update_of_author_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let created_by: Value = wire::read_value(r, &S_MODULE_UPDATE_OF_AUTHOR_0)?;
        let out = &port::module_update_of_author(created_by)?;
        wire::write_value(w, out, &S_MODULE_UPDATE_OF_AUTHOR_OUT)?;
        Ok(())
    })
}

static S_PIPELINE_UPDATED_BANNER_0: wire::Schema = wire::Schema::Dyn;

/// `pipelineUpdatedBanner` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__pipelineUpdatedBannerWire")]
pub fn pipeline_updated_banner_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_PIPELINE_UPDATED_BANNER_0)?;
        let out = &port::pipeline_updated_banner(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_GHOST_COLUMN_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `ghostColumnLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__ghostColumnLabelWire")]
pub fn ghost_column_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_GHOST_COLUMN_LABEL_0)?;
        let out = &port::ghost_column_label(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_STEP_NOT_IN_VERSION_MESSAGE_0: wire::Schema = wire::Schema::Dyn;

/// `stepNotInVersionMessage` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__stepNotInVersionMessageWire")]
pub fn step_not_in_version_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_STEP_NOT_IN_VERSION_MESSAGE_0)?;
        let out = &port::step_not_in_version_message(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_SHOWN_ENTRY_RULES_0: wire::Schema = wire::Schema::Dyn;

/// `shownEntryRules` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__shownEntryRulesWire")]
pub fn shown_entry_rules_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rules: Value = wire::read_value(r, &S_SHOWN_ENTRY_RULES_0)?;
        let module_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::shown_entry_rules(rules, module_names)?;
        w.string16(out);
        Ok(())
    })
}

static S_SHOWN_ENTRY_RULE_0: wire::Schema = wire::Schema::Dyn;

/// `shownEntryRule` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__shownEntryRuleWire")]
pub fn shown_entry_rule_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rule: Value = wire::read_value(r, &S_SHOWN_ENTRY_RULE_0)?;
        let module_names: Option<Value> = wire::read_dyn_opt(r)?;
        let kinds: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::shown_entry_rule(rule, module_names, kinds)?;
        w.string16(out);
        Ok(())
    })
}

static S_DIFF_VERSIONS_0: wire::Schema = wire::Schema::Dyn;
static S_DIFF_VERSIONS_1: wire::Schema = wire::Schema::Dyn;
static S_DIFF_VERSIONS_OUT: wire::Schema = wire::Schema::Dyn;

/// `diffVersions` over the binary wire.
#[wasm_bindgen(js_name = "core_pipelineversions_rs__diffVersionsWire")]
pub fn diff_versions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let from: Value = wire::read_value(r, &S_DIFF_VERSIONS_0)?;
        let to: Value = wire::read_value(r, &S_DIFF_VERSIONS_1)?;
        let module_names: Option<Value> = wire::read_dyn_opt(r)?;
        let agent_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::diff_versions(from, to, module_names, agent_names)?;
        wire::write_value(w, out, &S_DIFF_VERSIONS_OUT)?;
        Ok(())
    })
}
