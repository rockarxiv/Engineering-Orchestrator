//! `apps/desktop/src/main/schedule/`: the bindings of rust/desktop-schedule-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-schedule-rs/src/port.rs"]
pub mod port;
#[path = "desktop_schedule_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `isKnownTimeZone`.
fn is_known_time_zone_inner(time_zone: String) -> Result<bool, String> {
    let out = port::is_known_time_zone(time_zone)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__isKnownTimeZone")]
pub fn is_known_time_zone(time_zone: String) -> Result<bool, JsError> {
    is_known_time_zone_inner(time_zone).map_err(|e| JsError::new(&e))
}

/// `zonedPartsOf`.
fn zoned_parts_of_inner(instant: f64, time_zone: String) -> Result<String, String> {
    let out = port::zoned_parts_of(instant, time_zone)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__zonedPartsOf")]
pub fn zoned_parts_of(instant: f64, time_zone: String) -> Result<String, JsError> {
    zoned_parts_of_inner(instant, time_zone).map_err(|e| JsError::new(&e))
}

/// `offsetAt`.
fn offset_at_inner(instant: f64, time_zone: String) -> Result<f64, String> {
    let out = port::offset_at(instant, time_zone)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__offsetAt")]
pub fn offset_at(instant: f64, time_zone: String) -> Result<f64, JsError> {
    offset_at_inner(instant, time_zone).map_err(|e| JsError::new(&e))
}

/// `instantOfZoned`.
fn instant_of_zoned_inner(parts: String, time_zone: String) -> Result<f64, String> {
    let parts = crate::js::from_json(&parts)?;
    let out = port::instant_of_zoned(parts, time_zone)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__instantOfZoned")]
pub fn instant_of_zoned(parts: String, time_zone: String) -> Result<f64, JsError> {
    instant_of_zoned_inner(parts, time_zone).map_err(|e| JsError::new(&e))
}

/// `formatZonedClock`.
fn format_zoned_clock_inner(instant: f64, time_zone: String) -> Result<String, String> {
    let out = port::format_zoned_clock(instant, time_zone)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__formatZonedClock")]
pub fn format_zoned_clock(instant: f64, time_zone: String) -> Result<String, JsError> {
    format_zoned_clock_inner(instant, time_zone).map_err(|e| JsError::new(&e))
}

/// `parseCronExpression`.
fn parse_cron_expression_inner(expression: String) -> Result<String, String> {
    let out = port::parse_cron_expression(expression)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__parseCronExpression")]
pub fn parse_cron_expression(expression: String) -> Result<String, JsError> {
    parse_cron_expression_inner(expression).map_err(|e| JsError::new(&e))
}

/// `compileSchedule`.
fn compile_schedule_inner(schedule: String) -> Result<String, String> {
    let schedule = crate::js::from_json(&schedule)?;
    let out = port::compile_schedule(schedule)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__compileSchedule")]
pub fn compile_schedule(schedule: String) -> Result<String, JsError> {
    compile_schedule_inner(schedule).map_err(|e| JsError::new(&e))
}

/// `nextOccurrenceAfter`.
fn next_occurrence_after_inner(
    fields: String,
    after: f64,
    time_zone: String,
) -> Result<String, String> {
    let fields = crate::js::from_json(&fields)?;
    let out = port::next_occurrence_after(fields, after, time_zone)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_schedule_rs__nextOccurrenceAfter")]
pub fn next_occurrence_after(
    fields: String,
    after: f64,
    time_zone: String,
) -> Result<String, JsError> {
    next_occurrence_after_inner(fields, after, time_zone).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_schedule_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_schedule_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_schedule_rs__rustAnythingWireOut")]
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

static S_ZONED_PARTS_OF_OUT: wire::Schema = wire::Schema::Obj(&[
    ("year", wire::Schema::Num),
    ("month", wire::Schema::Num),
    ("day", wire::Schema::Num),
    ("hour", wire::Schema::Num),
    ("minute", wire::Schema::Num),
]);

/// `zonedPartsOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_schedule_rs__zonedPartsOfWire")]
pub fn zoned_parts_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let instant: f64 = r.f64()?;
        let time_zone: String = r.string16()?;
        let out = &port::zoned_parts_of(instant, time_zone)?;
        wire::write_value(w, out, &S_ZONED_PARTS_OF_OUT)?;
        Ok(())
    })
}

static S_INSTANT_OF_ZONED_0: wire::Schema = wire::Schema::Dyn;

/// `instantOfZoned` over the binary wire.
#[wasm_bindgen(js_name = "desktop_schedule_rs__instantOfZonedWire")]
pub fn instant_of_zoned_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let parts: Value = wire::read_value(r, &S_INSTANT_OF_ZONED_0)?;
        let time_zone: String = r.string16()?;
        let out = &port::instant_of_zoned(parts, time_zone)?;
        w.f64(*out);
        Ok(())
    })
}

/// `parseCronExpression` over the binary wire.
#[wasm_bindgen(js_name = "desktop_schedule_rs__parseCronExpressionWire")]
pub fn parse_cron_expression_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let expression: String = r.string16()?;
        let out = &port::parse_cron_expression(expression)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_COMPILE_SCHEDULE_0: wire::Schema = wire::Schema::Dyn;

/// `compileSchedule` over the binary wire.
#[wasm_bindgen(js_name = "desktop_schedule_rs__compileScheduleWire")]
pub fn compile_schedule_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schedule: Value = wire::read_value(r, &S_COMPILE_SCHEDULE_0)?;
        let out = &port::compile_schedule(schedule)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_NEXT_OCCURRENCE_AFTER_0: wire::Schema = wire::Schema::Dyn;
static S_NEXT_OCCURRENCE_AFTER_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Num);

/// `nextOccurrenceAfter` over the binary wire.
#[wasm_bindgen(js_name = "desktop_schedule_rs__nextOccurrenceAfterWire")]
pub fn next_occurrence_after_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let fields: Value = wire::read_value(r, &S_NEXT_OCCURRENCE_AFTER_0)?;
        let after: f64 = r.f64()?;
        let time_zone: String = r.string16()?;
        let out = &port::next_occurrence_after(fields, after, time_zone)?;
        wire::write_value(w, out, &S_NEXT_OCCURRENCE_AFTER_OUT)?;
        Ok(())
    })
}
