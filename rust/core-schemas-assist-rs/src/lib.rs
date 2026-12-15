//! JS bindings for `rust/core-schemas-assist-rs/safeParse.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `assistOutputSafeParse`.
fn assist_output_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_output_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistOutputSafeParse")]
pub fn assist_output_safe_parse(value: String) -> Result<String, JsError> {
    assist_output_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `assistDraftSafeParse`.
fn assist_draft_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_draft_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistDraftSafeParse")]
pub fn assist_draft_safe_parse(value: String) -> Result<String, JsError> {
    assist_draft_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `assistWaitingModuleSafeParse`.
fn assist_waiting_module_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_waiting_module_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistWaitingModuleSafeParse")]
pub fn assist_waiting_module_safe_parse(value: String) -> Result<String, JsError> {
    assist_waiting_module_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `assistModuleChangeSafeParse`.
fn assist_module_change_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_module_change_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistModuleChangeSafeParse")]
pub fn assist_module_change_safe_parse(value: String) -> Result<String, JsError> {
    assist_module_change_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `assistCardSafeParse`.
fn assist_card_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_card_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistCardSafeParse")]
pub fn assist_card_safe_parse(value: String) -> Result<String, JsError> {
    assist_card_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `cliToolsAssignCardSafeParse`.
fn cli_tools_assign_card_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::cli_tools_assign_card_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "cliToolsAssignCardSafeParse")]
pub fn cli_tools_assign_card_safe_parse(value: String) -> Result<String, JsError> {
    cli_tools_assign_card_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `jobCardTriggerSafeParse`.
fn job_card_trigger_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::job_card_trigger_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "jobCardTriggerSafeParse")]
pub fn job_card_trigger_safe_parse(value: String) -> Result<String, JsError> {
    job_card_trigger_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `jobCardTriggerEditSafeParse`.
fn job_card_trigger_edit_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::job_card_trigger_edit_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "jobCardTriggerEditSafeParse")]
pub fn job_card_trigger_edit_safe_parse(value: String) -> Result<String, JsError> {
    job_card_trigger_edit_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `jobCardTemplateSafeParse`.
fn job_card_template_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::job_card_template_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "jobCardTemplateSafeParse")]
pub fn job_card_template_safe_parse(value: String) -> Result<String, JsError> {
    job_card_template_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `jobWebhookCardActionSafeParse`.
fn job_webhook_card_action_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::job_webhook_card_action_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "jobWebhookCardActionSafeParse")]
pub fn job_webhook_card_action_safe_parse(value: String) -> Result<String, JsError> {
    job_webhook_card_action_safe_parse_inner(value).map_err(|e| JsError::new(&e))
}

/// `assistCardViewSafeParse`.
fn assist_card_view_safe_parse_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::assist_card_view_safe_parse(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "assistCardViewSafeParse")]
pub fn assist_card_view_safe_parse(value: String) -> Result<String, JsError> {
    assist_card_view_safe_parse_inner(value).map_err(|e| JsError::new(&e))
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

static S_ASSIST_OUTPUT_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_OUTPUT_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistOutputSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistOutputSafeParseWire")]
pub fn assist_output_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_OUTPUT_SAFE_PARSE_0)?;
        let out = &port::assist_output_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_OUTPUT_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_ASSIST_DRAFT_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_DRAFT_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistDraftSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistDraftSafeParseWire")]
pub fn assist_draft_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_DRAFT_SAFE_PARSE_0)?;
        let out = &port::assist_draft_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_DRAFT_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_ASSIST_WAITING_MODULE_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_WAITING_MODULE_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistWaitingModuleSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistWaitingModuleSafeParseWire")]
pub fn assist_waiting_module_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_WAITING_MODULE_SAFE_PARSE_0)?;
        let out = &port::assist_waiting_module_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_WAITING_MODULE_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_ASSIST_MODULE_CHANGE_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_MODULE_CHANGE_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistModuleChangeSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistModuleChangeSafeParseWire")]
pub fn assist_module_change_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_MODULE_CHANGE_SAFE_PARSE_0)?;
        let out = &port::assist_module_change_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_MODULE_CHANGE_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_ASSIST_CARD_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_CARD_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistCardSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistCardSafeParseWire")]
pub fn assist_card_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_CARD_SAFE_PARSE_0)?;
        let out = &port::assist_card_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_CARD_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_CLI_TOOLS_ASSIGN_CARD_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_CLI_TOOLS_ASSIGN_CARD_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `cliToolsAssignCardSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "cliToolsAssignCardSafeParseWire")]
pub fn cli_tools_assign_card_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_CLI_TOOLS_ASSIGN_CARD_SAFE_PARSE_0)?;
        let out = &port::cli_tools_assign_card_safe_parse(value)?;
        wire::write_value(w, out, &S_CLI_TOOLS_ASSIGN_CARD_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_JOB_CARD_TRIGGER_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_JOB_CARD_TRIGGER_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `jobCardTriggerSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "jobCardTriggerSafeParseWire")]
pub fn job_card_trigger_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_JOB_CARD_TRIGGER_SAFE_PARSE_0)?;
        let out = &port::job_card_trigger_safe_parse(value)?;
        wire::write_value(w, out, &S_JOB_CARD_TRIGGER_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_JOB_CARD_TRIGGER_EDIT_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_JOB_CARD_TRIGGER_EDIT_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `jobCardTriggerEditSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "jobCardTriggerEditSafeParseWire")]
pub fn job_card_trigger_edit_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_JOB_CARD_TRIGGER_EDIT_SAFE_PARSE_0)?;
        let out = &port::job_card_trigger_edit_safe_parse(value)?;
        wire::write_value(w, out, &S_JOB_CARD_TRIGGER_EDIT_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_JOB_CARD_TEMPLATE_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_JOB_CARD_TEMPLATE_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `jobCardTemplateSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "jobCardTemplateSafeParseWire")]
pub fn job_card_template_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_JOB_CARD_TEMPLATE_SAFE_PARSE_0)?;
        let out = &port::job_card_template_safe_parse(value)?;
        wire::write_value(w, out, &S_JOB_CARD_TEMPLATE_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_JOB_WEBHOOK_CARD_ACTION_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_JOB_WEBHOOK_CARD_ACTION_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `jobWebhookCardActionSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "jobWebhookCardActionSafeParseWire")]
pub fn job_webhook_card_action_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value =
            wire::read_value(r, &S_JOB_WEBHOOK_CARD_ACTION_SAFE_PARSE_0)?;
        let out = &port::job_webhook_card_action_safe_parse(value)?;
        wire::write_value(w, out, &S_JOB_WEBHOOK_CARD_ACTION_SAFE_PARSE_OUT)?;
        Ok(())
    })
}

static S_ASSIST_CARD_VIEW_SAFE_PARSE_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_CARD_VIEW_SAFE_PARSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `assistCardViewSafeParse` over the binary wire.
#[wasm_bindgen(js_name = "assistCardViewSafeParseWire")]
pub fn assist_card_view_safe_parse_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_ASSIST_CARD_VIEW_SAFE_PARSE_0)?;
        let out = &port::assist_card_view_safe_parse(value)?;
        wire::write_value(w, out, &S_ASSIST_CARD_VIEW_SAFE_PARSE_OUT)?;
        Ok(())
    })
}
