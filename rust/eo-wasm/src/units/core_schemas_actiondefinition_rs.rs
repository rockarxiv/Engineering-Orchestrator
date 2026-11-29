//! `packages/core/src/schemas/actionDefinition.ts`: the bindings of rust/core-schemas-actiondefinition-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-actiondefinition-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_actiondefinition_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `isUndispatchedAction`.
fn is_undispatched_action_inner(action: String) -> Result<bool, String> {
    let out = port::is_undispatched_action(action)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__isUndispatchedAction")]
pub fn is_undispatched_action(action: String) -> Result<bool, JsError> {
    is_undispatched_action_inner(action).map_err(|e| JsError::new(&e))
}

/// `fieldsFromList`.
fn fields_from_list_inner(fields: String) -> Result<String, String> {
    let fields = crate::js::from_json(&fields)?;
    let out = port::fields_from_list(fields)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__fieldsFromList")]
pub fn fields_from_list(fields: String) -> Result<String, JsError> {
    fields_from_list_inner(fields).map_err(|e| JsError::new(&e))
}

/// `proposedActionDraft`.
fn proposed_action_draft_inner(proposed: String) -> Result<String, String> {
    let proposed = crate::js::from_json(&proposed)?;
    let out = port::proposed_action_draft(proposed)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__proposedActionDraft")]
pub fn proposed_action_draft(proposed: String) -> Result<String, JsError> {
    proposed_action_draft_inner(proposed).map_err(|e| JsError::new(&e))
}

/// `proposedActionChange`.
fn proposed_action_change_inner(existing: String, proposed: String) -> Result<String, String> {
    let existing = crate::js::from_json(&existing)?;
    let proposed = crate::js::from_json(&proposed)?;
    let out = port::proposed_action_change(existing, proposed)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__proposedActionChange")]
pub fn proposed_action_change(existing: String, proposed: String) -> Result<String, JsError> {
    proposed_action_change_inner(existing, proposed).map_err(|e| JsError::new(&e))
}

/// `actionAnswerDocument`.
fn action_answer_document_inner(definition: String) -> Result<String, String> {
    let definition = crate::js::from_json(&definition)?;
    let out = port::action_answer_document(definition)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionAnswerDocument")]
pub fn action_answer_document(definition: String) -> Result<String, JsError> {
    action_answer_document_inner(definition).map_err(|e| JsError::new(&e))
}

/// `actionShapeFromSchema`.
fn action_shape_from_schema_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::action_shape_from_schema(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionShapeFromSchema")]
pub fn action_shape_from_schema(document: String) -> Result<String, JsError> {
    action_shape_from_schema_inner(document).map_err(|e| JsError::new(&e))
}

/// `renderActionDefinitionTask`.
fn render_action_definition_task_inner(definition: String) -> Result<String, String> {
    let definition = crate::js::from_json(&definition)?;
    let out = port::render_action_definition_task(definition)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__renderActionDefinitionTask")]
pub fn render_action_definition_task(definition: String) -> Result<String, JsError> {
    render_action_definition_task_inner(definition).map_err(|e| JsError::new(&e))
}

/// `actionAnswerSummary`.
fn action_answer_summary_inner(answer: String) -> Result<Option<String>, String> {
    let answer = crate::js::from_json(&answer)?;
    let out = port::action_answer_summary(answer)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionAnswerSummary")]
pub fn action_answer_summary(answer: String) -> Result<Option<String>, JsError> {
    action_answer_summary_inner(answer).map_err(|e| JsError::new(&e))
}

/// `keptDefinitionsNote`.
fn kept_definitions_note_inner(kept: String) -> Result<String, String> {
    let kept = crate::js::from_json(&kept)?;
    let out = port::kept_definitions_note(kept)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__keptDefinitionsNote")]
pub fn kept_definitions_note(kept: String) -> Result<String, JsError> {
    kept_definitions_note_inner(kept).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__rustAnythingWireOut")]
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

static S_FIELDS_FROM_LIST_0: wire::Schema = wire::Schema::Dyn;
static S_FIELDS_FROM_LIST_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `fieldsFromList` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__fieldsFromListWire")]
pub fn fields_from_list_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let fields: Value = wire::read_value(r, &S_FIELDS_FROM_LIST_0)?;
        let out = &port::fields_from_list(fields)?;
        wire::write_value(w, out, &S_FIELDS_FROM_LIST_OUT)?;
        Ok(())
    })
}

static S_PROPOSED_ACTION_DRAFT_0: wire::Schema = wire::Schema::Dyn;
static S_PROPOSED_ACTION_DRAFT_OUT: wire::Schema = wire::Schema::Dyn;

/// `proposedActionDraft` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__proposedActionDraftWire")]
pub fn proposed_action_draft_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let proposed: Value = wire::read_value(r, &S_PROPOSED_ACTION_DRAFT_0)?;
        let out = &port::proposed_action_draft(proposed)?;
        wire::write_value(w, out, &S_PROPOSED_ACTION_DRAFT_OUT)?;
        Ok(())
    })
}

static S_PROPOSED_ACTION_CHANGE_0: wire::Schema = wire::Schema::Dyn;
static S_PROPOSED_ACTION_CHANGE_1: wire::Schema = wire::Schema::Dyn;
static S_PROPOSED_ACTION_CHANGE_OUT: wire::Schema = wire::Schema::Dyn;

/// `proposedActionChange` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__proposedActionChangeWire")]
pub fn proposed_action_change_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let existing: Value = wire::read_value(r, &S_PROPOSED_ACTION_CHANGE_0)?;
        let proposed: Value = wire::read_value(r, &S_PROPOSED_ACTION_CHANGE_1)?;
        let out = &port::proposed_action_change(existing, proposed)?;
        wire::write_value(w, out, &S_PROPOSED_ACTION_CHANGE_OUT)?;
        Ok(())
    })
}

static S_ACTION_ANSWER_DOCUMENT_0: wire::Schema = wire::Schema::Dyn;
static S_ACTION_ANSWER_DOCUMENT_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `actionAnswerDocument` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionAnswerDocumentWire")]
pub fn action_answer_document_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let definition: Value = wire::read_value(r, &S_ACTION_ANSWER_DOCUMENT_0)?;
        let out = &port::action_answer_document(definition)?;
        wire::write_value(w, out, &S_ACTION_ANSWER_DOCUMENT_OUT)?;
        Ok(())
    })
}

static S_ACTION_SHAPE_FROM_SCHEMA_0: wire::Schema = wire::Schema::Dyn;
static S_ACTION_SHAPE_FROM_SCHEMA_OUT: wire::Schema = wire::Schema::Obj(&[
    ("results", wire::Schema::List(&wire::Schema::Dyn)),
    ("fields", wire::Schema::Map16(&wire::Schema::Dyn)),
]);

/// `actionShapeFromSchema` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionShapeFromSchemaWire")]
pub fn action_shape_from_schema_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_ACTION_SHAPE_FROM_SCHEMA_0)?;
        let out = &port::action_shape_from_schema(document)?;
        wire::write_value(w, out, &S_ACTION_SHAPE_FROM_SCHEMA_OUT)?;
        Ok(())
    })
}

static S_RENDER_ACTION_DEFINITION_TASK_0: wire::Schema = wire::Schema::Dyn;

/// `renderActionDefinitionTask` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__renderActionDefinitionTaskWire")]
pub fn render_action_definition_task_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let definition: Value = wire::read_value(r, &S_RENDER_ACTION_DEFINITION_TASK_0)?;
        let out = &port::render_action_definition_task(definition)?;
        w.string16(out);
        Ok(())
    })
}

static S_ACTION_ANSWER_SUMMARY_0: wire::Schema = wire::Schema::Dyn;

/// `actionAnswerSummary` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__actionAnswerSummaryWire")]
pub fn action_answer_summary_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let answer: Value = wire::read_value(r, &S_ACTION_ANSWER_SUMMARY_0)?;
        let out = &port::action_answer_summary(answer)?;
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

static S_KEPT_DEFINITIONS_NOTE_0: wire::Schema = wire::Schema::Dyn;

/// `keptDefinitionsNote` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_actiondefinition_rs__keptDefinitionsNoteWire")]
pub fn kept_definitions_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let kept: Value = wire::read_value(r, &S_KEPT_DEFINITIONS_NOTE_0)?;
        let out = &port::kept_definitions_note(kept)?;
        w.string16(out);
        Ok(())
    })
}
