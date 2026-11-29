//! `packages/core/src/policy.ts`: the bindings of rust/core-policy-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-policy-rs/src/port.rs"]
pub mod port;
#[path = "core_policy_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `backendAllowed`.
fn backend_allowed_inner(policy: String, provider: String) -> Result<bool, String> {
    let policy = crate::js::from_json(&policy)?;
    let out = port::backend_allowed(policy, provider)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__backendAllowed")]
pub fn backend_allowed(policy: String, provider: String) -> Result<bool, JsError> {
    backend_allowed_inner(policy, provider).map_err(|e| JsError::new(&e))
}

/// `disallowedBackendRefusal`.
fn disallowed_backend_refusal_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::disallowed_backend_refusal(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__disallowedBackendRefusal")]
pub fn disallowed_backend_refusal(input: String) -> Result<String, JsError> {
    disallowed_backend_refusal_inner(input).map_err(|e| JsError::new(&e))
}

/// `bindingRefusal`.
fn binding_refusal_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::binding_refusal(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__bindingRefusal")]
pub fn binding_refusal(input: String) -> Result<String, JsError> {
    binding_refusal_inner(input).map_err(|e| JsError::new(&e))
}

/// `moneyLabel`.
fn money_label_inner(cents: f64) -> Result<String, String> {
    let out = port::money_label(cents)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__moneyLabel")]
pub fn money_label(cents: f64) -> Result<String, JsError> {
    money_label_inner(cents).map_err(|e| JsError::new(&e))
}

/// `personBudgetLine`.
fn person_budget_line_inner(budget: String) -> Result<String, String> {
    let budget = crate::js::from_json(&budget)?;
    let out = port::person_budget_line(budget)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__personBudgetLine")]
pub fn person_budget_line(budget: String) -> Result<String, JsError> {
    person_budget_line_inner(budget).map_err(|e| JsError::new(&e))
}

/// `overPersonBudget`.
fn over_person_budget_inner(budget: String) -> Result<bool, String> {
    let budget = crate::js::from_json(&budget)?;
    let out = port::over_person_budget(budget)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__overPersonBudget")]
pub fn over_person_budget(budget: String) -> Result<bool, JsError> {
    over_person_budget_inner(budget).map_err(|e| JsError::new(&e))
}

/// `personBudgetAcross`.
fn person_budget_across_inner(budget_cents: f64, readings: String) -> Result<String, String> {
    let readings = crate::js::from_json(&readings)?;
    let out = port::person_budget_across(budget_cents, readings)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_policy_rs__personBudgetAcross")]
pub fn person_budget_across(budget_cents: f64, readings: String) -> Result<String, JsError> {
    person_budget_across_inner(budget_cents, readings).map_err(|e| JsError::new(&e))
}

/// `personBudgetRefusal`.
fn person_budget_refusal_inner(budget: String) -> Result<String, String> {
    let budget = crate::js::from_json(&budget)?;
    let out = port::person_budget_refusal(budget)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__personBudgetRefusal")]
pub fn person_budget_refusal(budget: String) -> Result<String, JsError> {
    person_budget_refusal_inner(budget).map_err(|e| JsError::new(&e))
}

/// `managedServerIds`.
fn managed_server_ids_inner(policy: String) -> Result<String, String> {
    let policy = crate::js::from_json(&policy)?;
    let out = port::managed_server_ids(policy)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_policy_rs__managedServerIds")]
pub fn managed_server_ids(policy: String) -> Result<String, JsError> {
    managed_server_ids_inner(policy).map_err(|e| JsError::new(&e))
}

/// `isManagedServer`.
fn is_managed_server_inner(policy: String, id: String) -> Result<bool, String> {
    let policy = crate::js::from_json(&policy)?;
    let out = port::is_managed_server(policy, id)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__isManagedServer")]
pub fn is_managed_server(policy: String, id: String) -> Result<bool, JsError> {
    is_managed_server_inner(policy, id).map_err(|e| JsError::new(&e))
}

/// `unavailableServerProblem`.
fn unavailable_server_problem_inner(name: String) -> Result<String, String> {
    let out = port::unavailable_server_problem(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__unavailableServerProblem")]
pub fn unavailable_server_problem(name: String) -> Result<String, JsError> {
    unavailable_server_problem_inner(name).map_err(|e| JsError::new(&e))
}

/// `managedServerRefusal`.
fn managed_server_refusal_inner(name: String) -> Result<String, String> {
    let out = port::managed_server_refusal(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_policy_rs__managedServerRefusal")]
pub fn managed_server_refusal(name: String) -> Result<String, JsError> {
    managed_server_refusal_inner(name).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_policy_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_policy_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_policy_rs__rustAnythingWireOut")]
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

static S_BACKEND_ALLOWED_0: wire::Schema = wire::Schema::Dyn;

/// `backendAllowed` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__backendAllowedWire")]
pub fn backend_allowed_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let policy: Value = wire::read_value(r, &S_BACKEND_ALLOWED_0)?;
        let provider: String = r.string16()?;
        let out = &port::backend_allowed(policy, provider)?;
        w.bool(*out);
        Ok(())
    })
}

static S_DISALLOWED_BACKEND_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `disallowedBackendRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__disallowedBackendRefusalWire")]
pub fn disallowed_backend_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_DISALLOWED_BACKEND_REFUSAL_0)?;
        let out = &port::disallowed_backend_refusal(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_BINDING_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `bindingRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__bindingRefusalWire")]
pub fn binding_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_BINDING_REFUSAL_0)?;
        let out = &port::binding_refusal(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_PERSON_BUDGET_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `personBudgetLine` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__personBudgetLineWire")]
pub fn person_budget_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let budget: Value = wire::read_value(r, &S_PERSON_BUDGET_LINE_0)?;
        let out = &port::person_budget_line(budget)?;
        w.string16(out);
        Ok(())
    })
}

static S_OVER_PERSON_BUDGET_0: wire::Schema = wire::Schema::Dyn;

/// `overPersonBudget` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__overPersonBudgetWire")]
pub fn over_person_budget_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let budget: Value = wire::read_value(r, &S_OVER_PERSON_BUDGET_0)?;
        let out = &port::over_person_budget(budget)?;
        w.bool(*out);
        Ok(())
    })
}

static S_PERSON_BUDGET_ACROSS_1: wire::Schema = wire::Schema::Dyn;
static S_PERSON_BUDGET_ACROSS_OUT: wire::Schema = wire::Schema::Dyn;

/// `personBudgetAcross` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__personBudgetAcrossWire")]
pub fn person_budget_across_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let budget_cents: f64 = r.f64()?;
        let readings: Value = wire::read_value(r, &S_PERSON_BUDGET_ACROSS_1)?;
        let out = &port::person_budget_across(budget_cents, readings)?;
        wire::write_value(w, out, &S_PERSON_BUDGET_ACROSS_OUT)?;
        Ok(())
    })
}

static S_PERSON_BUDGET_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `personBudgetRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__personBudgetRefusalWire")]
pub fn person_budget_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let budget: Value = wire::read_value(r, &S_PERSON_BUDGET_REFUSAL_0)?;
        let out = &port::person_budget_refusal(budget)?;
        w.string16(out);
        Ok(())
    })
}

static S_MANAGED_SERVER_IDS_0: wire::Schema = wire::Schema::Dyn;
static S_MANAGED_SERVER_IDS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `managedServerIds` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__managedServerIdsWire")]
pub fn managed_server_ids_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let policy: Value = wire::read_value(r, &S_MANAGED_SERVER_IDS_0)?;
        let out = &port::managed_server_ids(policy)?;
        wire::write_value(w, out, &S_MANAGED_SERVER_IDS_OUT)?;
        Ok(())
    })
}

static S_IS_MANAGED_SERVER_0: wire::Schema = wire::Schema::Dyn;

/// `isManagedServer` over the binary wire.
#[wasm_bindgen(js_name = "core_policy_rs__isManagedServerWire")]
pub fn is_managed_server_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let policy: Value = wire::read_value(r, &S_IS_MANAGED_SERVER_0)?;
        let id: String = r.string16()?;
        let out = &port::is_managed_server(policy, id)?;
        w.bool(*out);
        Ok(())
    })
}
