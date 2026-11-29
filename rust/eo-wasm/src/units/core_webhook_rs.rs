//! `packages/core/src/webhook.ts`: the bindings of rust/core-webhook-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-webhook-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-webhook-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `webhookPath`.
fn webhook_path_inner(path: String) -> Result<String, String> {
    let out = port::webhook_path(path)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__webhookPath")]
pub fn webhook_path(path: String) -> Result<String, JsError> {
    webhook_path_inner(path).map_err(|e| JsError::new(&e))
}

/// `webhookSigningString`.
fn webhook_signing_string_inner(timestamp: f64, raw_body: String) -> Result<String, String> {
    let out = port::webhook_signing_string(timestamp, raw_body)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__webhookSigningString")]
pub fn webhook_signing_string(timestamp: f64, raw_body: String) -> Result<String, JsError> {
    webhook_signing_string_inner(timestamp, raw_body).map_err(|e| JsError::new(&e))
}

/// `describeJobEventOutcome`.
fn describe_job_event_outcome_inner(outcome: String) -> Result<String, String> {
    let outcome = crate::js::from_json(&outcome)?;
    let out = port::describe_job_event_outcome(outcome)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__describeJobEventOutcome")]
pub fn describe_job_event_outcome(outcome: String) -> Result<String, JsError> {
    describe_job_event_outcome_inner(outcome).map_err(|e| JsError::new(&e))
}

/// `isJsonPointer`.
fn is_json_pointer_inner(pointer: String) -> Result<bool, String> {
    let out = port::is_json_pointer(pointer)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__isJsonPointer")]
pub fn is_json_pointer(pointer: String) -> Result<bool, JsError> {
    is_json_pointer_inner(pointer).map_err(|e| JsError::new(&e))
}

/// `resolveJsonPointer`.
fn resolve_json_pointer_inner(document: String, pointer: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::resolve_json_pointer(document, pointer)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__resolveJsonPointer")]
pub fn resolve_json_pointer(document: String, pointer: String) -> Result<String, JsError> {
    resolve_json_pointer_inner(document, pointer).map_err(|e| JsError::new(&e))
}

/// `webhookFieldText`.
fn webhook_field_text_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::webhook_field_text(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__webhookFieldText")]
pub fn webhook_field_text(value: String) -> Result<String, JsError> {
    webhook_field_text_inner(value).map_err(|e| JsError::new(&e))
}

/// `withJsonPointer`.
fn with_json_pointer_inner(
    document: String,
    pointer: String,
    value: String,
) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let value = crate::js::from_json(&value)?;
    let out = port::with_json_pointer(document, pointer, value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__withJsonPointer")]
pub fn with_json_pointer(
    document: String,
    pointer: String,
    value: String,
) -> Result<String, JsError> {
    with_json_pointer_inner(document, pointer, value).map_err(|e| JsError::new(&e))
}

/// `sampleWebhookPayload`.
fn sample_webhook_payload_inner(mapping: String, nonce: String) -> Result<String, String> {
    let mapping = crate::js::from_json(&mapping)?;
    let out = port::sample_webhook_payload(mapping, nonce)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_webhook_rs__sampleWebhookPayload")]
pub fn sample_webhook_payload(mapping: String, nonce: String) -> Result<String, JsError> {
    sample_webhook_payload_inner(mapping, nonce).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_webhook_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_webhook_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_webhook_rs__rustAnythingWireOut")]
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

static S_DESCRIBE_JOB_EVENT_OUTCOME_0: wire::Schema = wire::Schema::Dyn;
static S_DESCRIBE_JOB_EVENT_OUTCOME_OUT: wire::Schema = wire::Schema::Str16;

/// `describeJobEventOutcome` over the binary wire.
#[wasm_bindgen(js_name = "core_webhook_rs__describeJobEventOutcomeWire")]
pub fn describe_job_event_outcome_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let outcome: Value = wire::read_value(r, &S_DESCRIBE_JOB_EVENT_OUTCOME_0)?;
        let out = &port::describe_job_event_outcome(outcome)?;
        wire::write_value(w, out, &S_DESCRIBE_JOB_EVENT_OUTCOME_OUT)?;
        Ok(())
    })
}

static S_RESOLVE_JSON_POINTER_0: wire::Schema = wire::Schema::Dyn;
static S_RESOLVE_JSON_POINTER_OUT: wire::Schema = wire::Schema::Dyn;

/// `resolveJsonPointer` over the binary wire.
#[wasm_bindgen(js_name = "core_webhook_rs__resolveJsonPointerWire")]
pub fn resolve_json_pointer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_RESOLVE_JSON_POINTER_0)?;
        let pointer: String = r.string16()?;
        let out = &port::resolve_json_pointer(document, pointer)?;
        wire::write_value(w, out, &S_RESOLVE_JSON_POINTER_OUT)?;
        Ok(())
    })
}

static S_WEBHOOK_FIELD_TEXT_0: wire::Schema = wire::Schema::Dyn;
static S_WEBHOOK_FIELD_TEXT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `webhookFieldText` over the binary wire.
#[wasm_bindgen(js_name = "core_webhook_rs__webhookFieldTextWire")]
pub fn webhook_field_text_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: Value = wire::read_value(r, &S_WEBHOOK_FIELD_TEXT_0)?;
        let out = &port::webhook_field_text(value)?;
        wire::write_value(w, out, &S_WEBHOOK_FIELD_TEXT_OUT)?;
        Ok(())
    })
}

static S_WITH_JSON_POINTER_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_JSON_POINTER_2: wire::Schema = wire::Schema::Dyn;
static S_WITH_JSON_POINTER_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `withJsonPointer` over the binary wire.
#[wasm_bindgen(js_name = "core_webhook_rs__withJsonPointerWire")]
pub fn with_json_pointer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_WITH_JSON_POINTER_0)?;
        let pointer: String = r.string16()?;
        let value: Value = wire::read_value(r, &S_WITH_JSON_POINTER_2)?;
        let out = &port::with_json_pointer(document, pointer, value)?;
        wire::write_value(w, out, &S_WITH_JSON_POINTER_OUT)?;
        Ok(())
    })
}

static S_SAMPLE_WEBHOOK_PAYLOAD_0: wire::Schema = wire::Schema::Dyn;
static S_SAMPLE_WEBHOOK_PAYLOAD_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `sampleWebhookPayload` over the binary wire.
#[wasm_bindgen(js_name = "core_webhook_rs__sampleWebhookPayloadWire")]
pub fn sample_webhook_payload_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let mapping: Value = wire::read_value(r, &S_SAMPLE_WEBHOOK_PAYLOAD_0)?;
        let nonce: String = r.string16()?;
        let out = &port::sample_webhook_payload(mapping, nonce)?;
        wire::write_value(w, out, &S_SAMPLE_WEBHOOK_PAYLOAD_OUT)?;
        Ok(())
    })
}
