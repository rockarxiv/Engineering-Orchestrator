//! `packages/engine/src/entryRules.ts`: the bindings of rust/entryrules-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../entryrules-rs/src/port.rs"]
pub mod port;
#[path = "../../../entryrules-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `unmetEntryRules`.
fn unmet_entry_rules_inner(rules: String, facts: String, kinds: String) -> Result<String, String> {
    let rules = crate::js::from_json(&rules)?;
    let facts = crate::js::from_json(&facts)?;
    let kinds = crate::js::from_json(&kinds)?;
    let out = port::unmet_entry_rules(rules, facts, kinds)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "entryrules_rs__unmetEntryRules")]
pub fn unmet_entry_rules(rules: String, facts: String, kinds: String) -> Result<String, JsError> {
    unmet_entry_rules_inner(rules, facts, kinds).map_err(|e| JsError::new(&e))
}

/// `moduleEntryChecks`.
fn module_entry_checks_inner(rules: String, item_type: String) -> Result<String, String> {
    let rules = crate::js::from_json(&rules)?;
    let out = port::module_entry_checks(rules, item_type)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "entryrules_rs__moduleEntryChecks")]
pub fn module_entry_checks(rules: String, item_type: String) -> Result<String, JsError> {
    module_entry_checks_inner(rules, item_type).map_err(|e| JsError::new(&e))
}

/// `entryCheckModuleProblem`.
fn entry_check_module_problem_inner(module: String) -> Result<Option<String>, String> {
    let module = crate::js::from_json(&module)?;
    let out = port::entry_check_module_problem(module)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "entryrules_rs__entryCheckModuleProblem")]
pub fn entry_check_module_problem(module: String) -> Result<Option<String>, JsError> {
    entry_check_module_problem_inner(module).map_err(|e| JsError::new(&e))
}

/// `entryRefusal`.
fn entry_refusal_inner(
    pipeline_name: String,
    rules: String,
    facts: String,
    kinds: String,
) -> Result<String, String> {
    let rules = crate::js::from_json(&rules)?;
    let facts = crate::js::from_json(&facts)?;
    let kinds = crate::js::from_json(&kinds)?;
    let out = port::entry_refusal(pipeline_name, rules, facts, kinds)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "entryrules_rs__entryRefusal")]
pub fn entry_refusal(
    pipeline_name: String,
    rules: String,
    facts: String,
    kinds: String,
) -> Result<String, JsError> {
    entry_refusal_inner(pipeline_name, rules, facts, kinds).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "entryrules_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "entryrules_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "entryrules_rs__rustAnythingWireOut")]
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

static S_UNMET_ENTRY_RULES_0: wire::Schema = wire::Schema::Dyn;
static S_UNMET_ENTRY_RULES_1: wire::Schema = wire::Schema::Dyn;
static S_UNMET_ENTRY_RULES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `unmetEntryRules` over the binary wire.
#[wasm_bindgen(js_name = "entryrules_rs__unmetEntryRulesWire")]
pub fn unmet_entry_rules_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rules: Value = wire::read_value(r, &S_UNMET_ENTRY_RULES_0)?;
        let facts: Value = wire::read_value(r, &S_UNMET_ENTRY_RULES_1)?;
        let kinds: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::unmet_entry_rules(rules, facts, kinds)?;
        wire::write_value(w, out, &S_UNMET_ENTRY_RULES_OUT)?;
        Ok(())
    })
}

static S_MODULE_ENTRY_CHECKS_0: wire::Schema = wire::Schema::Dyn;
static S_MODULE_ENTRY_CHECKS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("module", wire::Schema::Str16),
    ("moduleVersion", wire::Schema::OptJs(&wire::Schema::Num)),
    ("rules", wire::Schema::List(&wire::Schema::Dyn)),
    ("timeoutMs", wire::Schema::Num),
]));

/// `moduleEntryChecks` over the binary wire.
#[wasm_bindgen(js_name = "entryrules_rs__moduleEntryChecksWire")]
pub fn module_entry_checks_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rules: Value = wire::read_value(r, &S_MODULE_ENTRY_CHECKS_0)?;
        let item_type: String = r.string16()?;
        let out = &port::module_entry_checks(rules, item_type)?;
        wire::write_value(w, out, &S_MODULE_ENTRY_CHECKS_OUT)?;
        Ok(())
    })
}

static S_ENTRY_CHECK_MODULE_PROBLEM_0: wire::Schema = wire::Schema::Dyn;

/// `entryCheckModuleProblem` over the binary wire.
#[wasm_bindgen(js_name = "entryrules_rs__entryCheckModuleProblemWire")]
pub fn entry_check_module_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let module: Value = wire::read_value(r, &S_ENTRY_CHECK_MODULE_PROBLEM_0)?;
        let out = &port::entry_check_module_problem(module)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_ENTRY_REFUSAL_1: wire::Schema = wire::Schema::Dyn;
static S_ENTRY_REFUSAL_2: wire::Schema = wire::Schema::Dyn;
static S_ENTRY_REFUSAL_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `entryRefusal` over the binary wire.
#[wasm_bindgen(js_name = "entryrules_rs__entryRefusalWire")]
pub fn entry_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let pipeline_name: String = r.string16()?;
        let rules: Value = wire::read_value(r, &S_ENTRY_REFUSAL_1)?;
        let facts: Value = wire::read_value(r, &S_ENTRY_REFUSAL_2)?;
        let kinds: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::entry_refusal(pipeline_name, rules, facts, kinds)?;
        wire::write_value(w, out, &S_ENTRY_REFUSAL_OUT)?;
        Ok(())
    })
}
