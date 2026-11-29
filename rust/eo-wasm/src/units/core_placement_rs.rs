//! `packages/core/src/placement.ts`: the bindings of rust/core-placement-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-placement-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-placement-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `runsOnLabel`.
fn runs_on_label_inner(r#where: String) -> Result<String, String> {
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::runs_on_label(r#where)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__runsOnLabel")]
pub fn runs_on_label(r#where: String) -> Result<String, JsError> {
    runs_on_label_inner(r#where).map_err(|e| JsError::new(&e))
}

/// `reasonsAgainst`.
fn reasons_against_inner(placement: String, r#where: String) -> Result<String, String> {
    let placement = crate::js::from_json(&placement)?;
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::reasons_against(placement, r#where)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_placement_rs__reasonsAgainst")]
pub fn reasons_against(placement: String, r#where: String) -> Result<String, JsError> {
    reasons_against_inner(placement, r#where).map_err(|e| JsError::new(&e))
}

/// `placementAllows`.
fn placement_allows_inner(placement: String, r#where: String) -> Result<bool, String> {
    let placement = crate::js::from_json(&placement)?;
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::placement_allows(placement, r#where)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__placementAllows")]
pub fn placement_allows(placement: String, r#where: String) -> Result<bool, JsError> {
    placement_allows_inner(placement, r#where).map_err(|e| JsError::new(&e))
}

/// `placementStranded`.
fn placement_stranded_inner(placement: String) -> Result<bool, String> {
    let placement = crate::js::from_json(&placement)?;
    let out = port::placement_stranded(placement)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__placementStranded")]
pub fn placement_stranded(placement: String) -> Result<bool, JsError> {
    placement_stranded_inner(placement).map_err(|e| JsError::new(&e))
}

/// `placementReason`.
fn placement_reason_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::placement_reason(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_placement_rs__placementReason")]
pub fn placement_reason(input: String) -> Result<String, JsError> {
    placement_reason_inner(input).map_err(|e| JsError::new(&e))
}

/// `placementRefusal`.
fn placement_refusal_inner(placement: String, r#where: String) -> Result<String, String> {
    let placement = crate::js::from_json(&placement)?;
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::placement_refusal(placement, r#where)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__placementRefusal")]
pub fn placement_refusal(placement: String, r#where: String) -> Result<String, JsError> {
    placement_refusal_inner(placement, r#where).map_err(|e| JsError::new(&e))
}

/// `placementSummary`.
fn placement_summary_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::placement_summary(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__placementSummary")]
pub fn placement_summary(input: String) -> Result<String, JsError> {
    placement_summary_inner(input).map_err(|e| JsError::new(&e))
}

/// `jobMachineLine`.
fn job_machine_line_inner(machine: String, now: f64) -> Result<String, String> {
    let machine = crate::js::from_json(&machine)?;
    let out = port::job_machine_line(machine, now)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_placement_rs__jobMachineLine")]
pub fn job_machine_line(machine: String, now: f64) -> Result<String, JsError> {
    job_machine_line_inner(machine, now).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_placement_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_placement_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_placement_rs__rustAnythingWireOut")]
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

static S_RUNS_ON_LABEL_0: wire::Schema = wire::Schema::Dyn;

/// `runsOnLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__runsOnLabelWire")]
pub fn runs_on_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#where: Value = wire::read_value(r, &S_RUNS_ON_LABEL_0)?;
        let out = &port::runs_on_label(r#where)?;
        w.string16(out);
        Ok(())
    })
}

static S_REASONS_AGAINST_0: wire::Schema = wire::Schema::Dyn;
static S_REASONS_AGAINST_1: wire::Schema = wire::Schema::Dyn;
static S_REASONS_AGAINST_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `reasonsAgainst` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__reasonsAgainstWire")]
pub fn reasons_against_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let placement: Value = wire::read_value(r, &S_REASONS_AGAINST_0)?;
        let r#where: Value = wire::read_value(r, &S_REASONS_AGAINST_1)?;
        let out = &port::reasons_against(placement, r#where)?;
        wire::write_value(w, out, &S_REASONS_AGAINST_OUT)?;
        Ok(())
    })
}

static S_PLACEMENT_ALLOWS_0: wire::Schema = wire::Schema::Dyn;
static S_PLACEMENT_ALLOWS_1: wire::Schema = wire::Schema::Dyn;

/// `placementAllows` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__placementAllowsWire")]
pub fn placement_allows_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let placement: Value = wire::read_value(r, &S_PLACEMENT_ALLOWS_0)?;
        let r#where: Value = wire::read_value(r, &S_PLACEMENT_ALLOWS_1)?;
        let out = &port::placement_allows(placement, r#where)?;
        w.bool(*out);
        Ok(())
    })
}

static S_PLACEMENT_STRANDED_0: wire::Schema = wire::Schema::Dyn;

/// `placementStranded` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__placementStrandedWire")]
pub fn placement_stranded_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let placement: Value = wire::read_value(r, &S_PLACEMENT_STRANDED_0)?;
        let out = &port::placement_stranded(placement)?;
        w.bool(*out);
        Ok(())
    })
}

static S_PLACEMENT_REASON_0: wire::Schema = wire::Schema::Dyn;
static S_PLACEMENT_REASON_OUT: wire::Schema = wire::Schema::Dyn;

/// `placementReason` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__placementReasonWire")]
pub fn placement_reason_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_PLACEMENT_REASON_0)?;
        let out = &port::placement_reason(input)?;
        wire::write_value(w, out, &S_PLACEMENT_REASON_OUT)?;
        Ok(())
    })
}

static S_PLACEMENT_REFUSAL_0: wire::Schema = wire::Schema::Dyn;
static S_PLACEMENT_REFUSAL_1: wire::Schema = wire::Schema::Dyn;

/// `placementRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__placementRefusalWire")]
pub fn placement_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let placement: Value = wire::read_value(r, &S_PLACEMENT_REFUSAL_0)?;
        let r#where: Value = wire::read_value(r, &S_PLACEMENT_REFUSAL_1)?;
        let out = &port::placement_refusal(placement, r#where)?;
        w.string16(out);
        Ok(())
    })
}

static S_PLACEMENT_SUMMARY_0: wire::Schema = wire::Schema::Dyn;

/// `placementSummary` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__placementSummaryWire")]
pub fn placement_summary_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_PLACEMENT_SUMMARY_0)?;
        let out = &port::placement_summary(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_JOB_MACHINE_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `jobMachineLine` over the binary wire.
#[wasm_bindgen(js_name = "core_placement_rs__jobMachineLineWire")]
pub fn job_machine_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let machine: Value = wire::read_value(r, &S_JOB_MACHINE_LINE_0)?;
        let now: f64 = r.f64()?;
        let out = &port::job_machine_line(machine, now)?;
        w.string16(out);
        Ok(())
    })
}
