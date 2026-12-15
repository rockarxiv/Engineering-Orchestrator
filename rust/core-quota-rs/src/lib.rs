//! JS bindings for `packages/core/src/quota.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `isQuotaRefusal`.
fn is_quota_refusal_inner(event: String) -> Result<bool, String> {
    let event = crate::js::from_json(&event)?;
    let out = port::is_quota_refusal(event)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isQuotaRefusal")]
pub fn is_quota_refusal(event: String) -> Result<bool, JsError> {
    is_quota_refusal_inner(event).map_err(|e| JsError::new(&e))
}

/// `isUnnamedWindow`.
fn is_unnamed_window_inner(window: String) -> Result<bool, String> {
    let out = port::is_unnamed_window(window)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isUnnamedWindow")]
pub fn is_unnamed_window(window: String) -> Result<bool, JsError> {
    is_unnamed_window_inner(window).map_err(|e| JsError::new(&e))
}

/// `quotaResetAt`.
fn quota_reset_at_inner(resets_at: Option<f64>, now: f64) -> Result<String, String> {
    let out = port::quota_reset_at(resets_at, now)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "quotaResetAt")]
pub fn quota_reset_at(resets_at: Option<f64>, now: f64) -> Result<String, JsError> {
    quota_reset_at_inner(resets_at, now).map_err(|e| JsError::new(&e))
}

/// `describeQuotaReset`.
fn describe_quota_reset_inner(resets_at: Option<f64>, now: f64) -> Result<String, String> {
    let out = port::describe_quota_reset(resets_at, now)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "describeQuotaReset")]
pub fn describe_quota_reset(resets_at: Option<f64>, now: f64) -> Result<String, JsError> {
    describe_quota_reset_inner(resets_at, now).map_err(|e| JsError::new(&e))
}

/// `quotaWindowPhrase`.
fn quota_window_phrase_inner(window: String) -> Result<String, String> {
    let out = port::quota_window_phrase(window)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "quotaWindowPhrase")]
pub fn quota_window_phrase(window: String) -> Result<String, JsError> {
    quota_window_phrase_inner(window).map_err(|e| JsError::new(&e))
}

/// `quotaStopReason`.
fn quota_stop_reason_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::quota_stop_reason(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "quotaStopReason")]
pub fn quota_stop_reason(input: String) -> Result<String, JsError> {
    quota_stop_reason_inner(input).map_err(|e| JsError::new(&e))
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

static S_IS_QUOTA_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `isQuotaRefusal` over the binary wire.
#[wasm_bindgen(js_name = "isQuotaRefusalWire")]
pub fn is_quota_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let event: Value = wire::read_value(r, &S_IS_QUOTA_REFUSAL_0)?;
        let out = &port::is_quota_refusal(event)?;
        w.bool(*out);
        Ok(())
    })
}

static S_QUOTA_RESET_AT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Num);

/// `quotaResetAt` over the binary wire.
#[wasm_bindgen(js_name = "quotaResetAtWire")]
pub fn quota_reset_at_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let resets_at: Option<f64> = r.opt_js(|r| r.f64())?;
        let now: f64 = r.f64()?;
        let out = &port::quota_reset_at(resets_at, now)?;
        wire::write_value(w, out, &S_QUOTA_RESET_AT_OUT)?;
        Ok(())
    })
}

static S_QUOTA_STOP_REASON_0: wire::Schema = wire::Schema::Dyn;

/// `quotaStopReason` over the binary wire.
#[wasm_bindgen(js_name = "quotaStopReasonWire")]
pub fn quota_stop_reason_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_QUOTA_STOP_REASON_0)?;
        let out = &port::quota_stop_reason(input)?;
        w.string16(out);
        Ok(())
    })
}
