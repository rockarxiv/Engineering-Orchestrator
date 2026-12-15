//! `packages/core/src/registry/index.ts`: the bindings of rust/core-registry-index-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-registry-index-rs/src/port.rs"]
pub mod port;
#[path = "core_registry_index_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `qualifiedItemType`.
fn qualified_item_type_inner(r#ref: String) -> Result<String, String> {
    let r#ref = crate::js::from_json(&r#ref)?;
    let out = port::qualified_item_type(r#ref)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_registry_index_rs__qualifiedItemType")]
pub fn qualified_item_type(r#ref: String) -> Result<String, JsError> {
    qualified_item_type_inner(r#ref).map_err(|e| JsError::new(&e))
}

/// `parseQualifiedItemType`.
fn parse_qualified_item_type_inner(qualified: String) -> Result<String, String> {
    let out = port::parse_qualified_item_type(qualified)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_registry_index_rs__parseQualifiedItemType")]
pub fn parse_qualified_item_type(qualified: String) -> Result<String, JsError> {
    parse_qualified_item_type_inner(qualified).map_err(|e| JsError::new(&e))
}

/// `actionSettingsOf`.
fn action_settings_of_inner(rows: String) -> Result<String, String> {
    let rows = crate::js::from_json(&rows)?;
    let out = port::action_settings_of(rows)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_registry_index_rs__actionSettingsOf")]
pub fn action_settings_of(rows: String) -> Result<String, JsError> {
    action_settings_of_inner(rows).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_registry_index_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_registry_index_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_registry_index_rs__rustAnythingWireOut")]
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

static S_QUALIFIED_ITEM_TYPE_0: wire::Schema = wire::Schema::Dyn;

/// `qualifiedItemType` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_index_rs__qualifiedItemTypeWire")]
pub fn qualified_item_type_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#ref: Value = wire::read_value(r, &S_QUALIFIED_ITEM_TYPE_0)?;
        let out = &port::qualified_item_type(r#ref)?;
        w.string16(out);
        Ok(())
    })
}

static S_PARSE_QUALIFIED_ITEM_TYPE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("packSlug", wire::Schema::Str16),
    ("slug", wire::Schema::Str16),
]));

/// `parseQualifiedItemType` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_index_rs__parseQualifiedItemTypeWire")]
pub fn parse_qualified_item_type_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let qualified: String = r.string16()?;
        let out = &port::parse_qualified_item_type(qualified)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_PARSE_QUALIFIED_ITEM_TYPE_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_ACTION_SETTINGS_OF_0: wire::Schema = wire::Schema::Dyn;

/// `actionSettingsOf` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_index_rs__actionSettingsOfWire")]
pub fn action_settings_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let rows: Value = wire::read_value(r, &S_ACTION_SETTINGS_OF_0)?;
        let out = &port::action_settings_of(rows)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}
