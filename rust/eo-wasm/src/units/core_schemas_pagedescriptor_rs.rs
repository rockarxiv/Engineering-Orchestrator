//! `packages/core/src/schemas/pageDescriptor.ts`: the bindings of rust/core-schemas-pagedescriptor-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-pagedescriptor-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_pagedescriptor_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `proposedItemPath`.
fn proposed_item_path_inner(message_id: String, index: f64) -> Result<String, String> {
    let out = port::proposed_item_path(message_id, index)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__proposedItemPath")]
pub fn proposed_item_path(message_id: String, index: f64) -> Result<String, JsError> {
    proposed_item_path_inner(message_id, index).map_err(|e| JsError::new(&e))
}

/// `pipelineChangesPath`.
fn pipeline_changes_path_inner(pipeline_id: String, compared: String) -> Result<String, String> {
    let compared = crate::js::from_json(&compared)?;
    let out = port::pipeline_changes_path(pipeline_id, compared)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__pipelineChangesPath")]
pub fn pipeline_changes_path(pipeline_id: String, compared: String) -> Result<String, JsError> {
    pipeline_changes_path_inner(pipeline_id, compared).map_err(|e| JsError::new(&e))
}

/// `changesShown`.
fn changes_shown_inner(compared: String) -> Result<String, String> {
    let compared = crate::js::from_json(&compared)?;
    let out = port::changes_shown(compared)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__changesShown")]
pub fn changes_shown(compared: String) -> Result<String, JsError> {
    changes_shown_inner(compared).map_err(|e| JsError::new(&e))
}

/// `assistPageRouteOf`.
fn assist_page_route_of_inner(page: String) -> Result<String, String> {
    let page = crate::js::from_json(&page)?;
    let out = port::assist_page_route_of(page)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__assistPageRouteOf")]
pub fn assist_page_route_of(page: String) -> Result<String, JsError> {
    assist_page_route_of_inner(page).map_err(|e| JsError::new(&e))
}

/// `assistPageSubjectOf`.
fn assist_page_subject_of_inner(page: String, implied: String) -> Result<String, String> {
    let page = crate::js::from_json(&page)?;
    let implied = crate::js::from_json(&implied)?;
    let out = port::assist_page_subject_of(page, implied)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__assistPageSubjectOf")]
pub fn assist_page_subject_of(page: String, implied: String) -> Result<String, JsError> {
    assist_page_subject_of_inner(page, implied).map_err(|e| JsError::new(&e))
}

/// `isChatHomeRoute`.
fn is_chat_home_route_inner(pathname: String) -> Result<bool, String> {
    let out = port::is_chat_home_route(pathname)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__isChatHomeRoute")]
pub fn is_chat_home_route(pathname: String) -> Result<bool, JsError> {
    is_chat_home_route_inner(pathname).map_err(|e| JsError::new(&e))
}

/// `isCanvasWindowSearch`.
fn is_canvas_window_search_inner(search: String) -> Result<bool, String> {
    let out = port::is_canvas_window_search(search)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__isCanvasWindowSearch")]
pub fn is_canvas_window_search(search: String) -> Result<bool, JsError> {
    is_canvas_window_search_inner(search).map_err(|e| JsError::new(&e))
}

/// `pageDescriptorFor`.
fn page_descriptor_for_inner(pathname: String) -> Result<String, String> {
    let out = port::page_descriptor_for(pathname)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__pageDescriptorFor")]
pub fn page_descriptor_for(pathname: String) -> Result<String, JsError> {
    page_descriptor_for_inner(pathname).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__rustAnythingWireOut")]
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

static S_PIPELINE_CHANGES_PATH_1: wire::Schema = wire::Schema::Dyn;

/// `pipelineChangesPath` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__pipelineChangesPathWire")]
pub fn pipeline_changes_path_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let pipeline_id: String = r.string16()?;
        let compared: Value = wire::read_value(r, &S_PIPELINE_CHANGES_PATH_1)?;
        let out = &port::pipeline_changes_path(pipeline_id, compared)?;
        w.string16(out);
        Ok(())
    })
}

static S_CHANGES_SHOWN_0: wire::Schema = wire::Schema::Dyn;
static S_CHANGES_SHOWN_OUT: wire::Schema = wire::Schema::Obj(&[
    ("local", wire::Schema::Bool),
    ("versions", wire::Schema::Bool),
]);

/// `changesShown` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__changesShownWire")]
pub fn changes_shown_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let compared: Value = wire::read_value(r, &S_CHANGES_SHOWN_0)?;
        let out = &port::changes_shown(compared)?;
        wire::write_value(w, out, &S_CHANGES_SHOWN_OUT)?;
        Ok(())
    })
}

static S_ASSIST_PAGE_ROUTE_OF_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_PAGE_ROUTE_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("route", wire::Schema::Str16),
    ("param", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("key", wire::Schema::Str16),
    ("implied", wire::Schema::OptJs(&wire::Schema::Bool)),
]));

/// `assistPageRouteOf` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__assistPageRouteOfWire")]
pub fn assist_page_route_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let page: Value = wire::read_value(r, &S_ASSIST_PAGE_ROUTE_OF_0)?;
        let out = &port::assist_page_route_of(page)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_ASSIST_PAGE_ROUTE_OF_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_ASSIST_PAGE_SUBJECT_OF_0: wire::Schema = wire::Schema::Dyn;
static S_ASSIST_PAGE_SUBJECT_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `assistPageSubjectOf` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__assistPageSubjectOfWire")]
pub fn assist_page_subject_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let page: Value = wire::read_value(r, &S_ASSIST_PAGE_SUBJECT_OF_0)?;
        let implied: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::assist_page_subject_of(page, implied)?;
        wire::write_value(w, out, &S_ASSIST_PAGE_SUBJECT_OF_OUT)?;
        Ok(())
    })
}

static S_PAGE_DESCRIPTOR_FOR_OUT: wire::Schema = wire::Schema::Dyn;

/// `pageDescriptorFor` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_pagedescriptor_rs__pageDescriptorForWire")]
pub fn page_descriptor_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let pathname: String = r.string16()?;
        let out = &port::page_descriptor_for(pathname)?;
        wire::write_value(w, out, &S_PAGE_DESCRIPTOR_FOR_OUT)?;
        Ok(())
    })
}
