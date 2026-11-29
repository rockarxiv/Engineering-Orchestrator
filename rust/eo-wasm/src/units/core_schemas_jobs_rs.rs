//! `packages/core/src/schemas/jobs.ts`: the bindings of rust/core-schemas-jobs-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-jobs-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_jobs_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `describeJobTrigger`.
fn describe_job_trigger_inner(trigger: String) -> Result<String, String> {
    let trigger = crate::js::from_json(&trigger)?;
    let out = port::describe_job_trigger(trigger)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeJobTrigger")]
pub fn describe_job_trigger(trigger: String) -> Result<String, JsError> {
    describe_job_trigger_inner(trigger).map_err(|e| JsError::new(&e))
}

/// `describeItemOriginKind`.
fn describe_item_origin_kind_inner(trigger: String) -> Result<String, String> {
    let trigger = crate::js::from_json(&trigger)?;
    let out = port::describe_item_origin_kind(trigger)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeItemOriginKind")]
pub fn describe_item_origin_kind(trigger: String) -> Result<String, JsError> {
    describe_item_origin_kind_inner(trigger).map_err(|e| JsError::new(&e))
}

/// `describeJobSchedule`.
fn describe_job_schedule_inner(schedule: String) -> Result<String, String> {
    let schedule = crate::js::from_json(&schedule)?;
    let out = port::describe_job_schedule(schedule)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeJobSchedule")]
pub fn describe_job_schedule(schedule: String) -> Result<String, JsError> {
    describe_job_schedule_inner(schedule).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__rustAnythingWireOut")]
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

static S_DESCRIBE_JOB_TRIGGER_0: wire::Schema = wire::Schema::Dyn;

/// `describeJobTrigger` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeJobTriggerWire")]
pub fn describe_job_trigger_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let trigger: serde_json::Value = wire::read_value(r, &S_DESCRIBE_JOB_TRIGGER_0)?;
        let out = &port::describe_job_trigger(trigger)?;
        w.string16(out);
        Ok(())
    })
}

static S_DESCRIBE_ITEM_ORIGIN_KIND_0: wire::Schema = wire::Schema::Dyn;

/// `describeItemOriginKind` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeItemOriginKindWire")]
pub fn describe_item_origin_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let trigger: serde_json::Value = wire::read_value(r, &S_DESCRIBE_ITEM_ORIGIN_KIND_0)?;
        let out = &port::describe_item_origin_kind(trigger)?;
        w.string16(out);
        Ok(())
    })
}

static S_DESCRIBE_JOB_SCHEDULE_0: wire::Schema = wire::Schema::Dyn;

/// `describeJobSchedule` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_jobs_rs__describeJobScheduleWire")]
pub fn describe_job_schedule_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schedule: serde_json::Value = wire::read_value(r, &S_DESCRIBE_JOB_SCHEDULE_0)?;
        let out = &port::describe_job_schedule(schedule)?;
        w.string16(out);
        Ok(())
    })
}
