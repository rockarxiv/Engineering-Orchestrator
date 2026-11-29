//! JS bindings for `packages/core/src/schemas/pipelineExport.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `documentBoards`.
fn document_boards_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::document_boards(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "documentBoards")]
pub fn document_boards(document: String) -> Result<String, JsError> {
    document_boards_inner(document).map_err(|e| JsError::new(&e))
}

/// `documentSteps`.
fn document_steps_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::document_steps(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "documentSteps")]
pub fn document_steps(document: String) -> Result<String, JsError> {
    document_steps_inner(document).map_err(|e| JsError::new(&e))
}

/// `boardHolding`.
fn board_holding_inner(document: String, step_ids: String) -> Result<Option<f64>, String> {
    let document = crate::js::from_json(&document)?;
    let step_ids = crate::js::from_json(&step_ids)?;
    let out = port::board_holding(document, step_ids)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "boardHolding")]
pub fn board_holding(document: String, step_ids: String) -> Result<Option<f64>, JsError> {
    board_holding_inner(document, step_ids).map_err(|e| JsError::new(&e))
}

/// `boardWithKey`.
fn board_with_key_inner(document: String, key: Option<String>) -> Result<Option<f64>, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::board_with_key(document, key)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "boardWithKey")]
pub fn board_with_key(document: String, key: Option<String>) -> Result<Option<f64>, JsError> {
    board_with_key_inner(document, key).map_err(|e| JsError::new(&e))
}

/// `sameBoard`.
fn same_board_inner(base: String, step_ids: String, next: String) -> Result<Option<f64>, String> {
    let base = crate::js::from_json(&base)?;
    let step_ids = crate::js::from_json(&step_ids)?;
    let next = crate::js::from_json(&next)?;
    let out = port::same_board(base, step_ids, next)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "sameBoard")]
pub fn same_board(base: String, step_ids: String, next: String) -> Result<Option<f64>, JsError> {
    same_board_inner(base, step_ids, next).map_err(|e| JsError::new(&e))
}

/// `boardDocument`.
fn board_document_inner(document: String, index: f64) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::board_document(document, index)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "boardDocument")]
pub fn board_document(document: String, index: f64) -> Result<String, JsError> {
    board_document_inner(document, index).map_err(|e| JsError::new(&e))
}

/// `roleAskingForAdminGrant`.
fn role_asking_for_admin_grant_inner(document: String) -> Result<Option<String>, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::role_asking_for_admin_grant(document)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "roleAskingForAdminGrant")]
pub fn role_asking_for_admin_grant(document: String) -> Result<Option<String>, JsError> {
    role_asking_for_admin_grant_inner(document).map_err(|e| JsError::new(&e))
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

static S_DOCUMENT_BOARDS_0: wire::Schema = wire::Schema::Dyn;
static S_DOCUMENT_BOARDS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `documentBoards` over the binary wire.
#[wasm_bindgen(js_name = "documentBoardsWire")]
pub fn document_boards_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_DOCUMENT_BOARDS_0)?;
        let out = &port::document_boards(document)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_DOCUMENT_BOARDS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_DOCUMENT_STEPS_0: wire::Schema = wire::Schema::Dyn;
static S_DOCUMENT_STEPS_OUT: wire::Schema = wire::Schema::Dyn;

/// `documentSteps` over the binary wire.
#[wasm_bindgen(js_name = "documentStepsWire")]
pub fn document_steps_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_DOCUMENT_STEPS_0)?;
        let out = &port::document_steps(document)?;
        wire::write_value(w, out, &S_DOCUMENT_STEPS_OUT)?;
        Ok(())
    })
}

static S_BOARD_HOLDING_0: wire::Schema = wire::Schema::Dyn;
static S_BOARD_HOLDING_1: wire::Schema = wire::Schema::Dyn;

/// `boardHolding` over the binary wire.
#[wasm_bindgen(js_name = "boardHoldingWire")]
pub fn board_holding_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_BOARD_HOLDING_0)?;
        let step_ids: serde_json::Value = wire::read_value(r, &S_BOARD_HOLDING_1)?;
        let out = &port::board_holding(document, step_ids)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_BOARD_WITH_KEY_0: wire::Schema = wire::Schema::Dyn;

/// `boardWithKey` over the binary wire.
#[wasm_bindgen(js_name = "boardWithKeyWire")]
pub fn board_with_key_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_BOARD_WITH_KEY_0)?;
        let key: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::board_with_key(document, key)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_SAME_BOARD_0: wire::Schema = wire::Schema::Dyn;
static S_SAME_BOARD_1: wire::Schema = wire::Schema::Dyn;
static S_SAME_BOARD_2: wire::Schema = wire::Schema::Dyn;

/// `sameBoard` over the binary wire.
#[wasm_bindgen(js_name = "sameBoardWire")]
pub fn same_board_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let base: serde_json::Value = wire::read_value(r, &S_SAME_BOARD_0)?;
        let step_ids: serde_json::Value = wire::read_value(r, &S_SAME_BOARD_1)?;
        let next: serde_json::Value = wire::read_value(r, &S_SAME_BOARD_2)?;
        let out = &port::same_board(base, step_ids, next)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_BOARD_DOCUMENT_0: wire::Schema = wire::Schema::Dyn;
static S_BOARD_DOCUMENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `boardDocument` over the binary wire.
#[wasm_bindgen(js_name = "boardDocumentWire")]
pub fn board_document_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_BOARD_DOCUMENT_0)?;
        let index: f64 = r.f64()?;
        let out = &port::board_document(document, index)?;
        wire::write_value(w, out, &S_BOARD_DOCUMENT_OUT)?;
        Ok(())
    })
}

static S_ROLE_ASKING_FOR_ADMIN_GRANT_0: wire::Schema = wire::Schema::Dyn;

/// `roleAskingForAdminGrant` over the binary wire.
#[wasm_bindgen(js_name = "roleAskingForAdminGrantWire")]
pub fn role_asking_for_admin_grant_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: serde_json::Value = wire::read_value(r, &S_ROLE_ASKING_FOR_ADMIN_GRANT_0)?;
        let out = &port::role_asking_for_admin_grant(document)?;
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
