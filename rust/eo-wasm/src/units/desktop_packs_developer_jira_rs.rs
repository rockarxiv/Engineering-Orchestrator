//! `apps/desktop/src/main/packs/developer/jira/`: the bindings of rust/desktop-packs-developer-jira-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-packs-developer-jira-rs/src/port.rs"]
pub mod port;
#[path = "desktop_packs_developer_jira_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `authHeader`.
fn auth_header_inner(connection: String) -> Result<String, String> {
    let connection = crate::js::from_json(&connection)?;
    let out = port::auth_header(connection)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__authHeader")]
pub fn auth_header(connection: String) -> Result<String, JsError> {
    auth_header_inner(connection).map_err(|e| JsError::new(&e))
}

/// `normaliseBaseUrl`.
fn normalise_base_url_inner(base_url: String) -> Result<String, String> {
    let out = port::normalise_base_url(base_url)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__normaliseBaseUrl")]
pub fn normalise_base_url(base_url: String) -> Result<String, JsError> {
    normalise_base_url_inner(base_url).map_err(|e| JsError::new(&e))
}

/// `toAdf`.
fn to_adf_inner(text: String) -> Result<String, String> {
    let out = port::to_adf(text)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toAdf")]
pub fn to_adf(text: String) -> Result<String, JsError> {
    to_adf_inner(text).map_err(|e| JsError::new(&e))
}

/// `fromAdf`.
fn from_adf_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::from_adf(value)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__fromAdf")]
pub fn from_adf(value: String) -> Result<String, JsError> {
    from_adf_inner(value).map_err(|e| JsError::new(&e))
}

/// `toField`.
fn to_field_inner(raw: String) -> Result<String, String> {
    let raw = crate::js::from_json(&raw)?;
    let out = port::to_field(raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toField")]
pub fn to_field(raw: String) -> Result<String, JsError> {
    to_field_inner(raw).map_err(|e| JsError::new(&e))
}

/// `toJiraDescription`.
fn to_jira_description_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::to_jira_description(item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toJiraDescription")]
pub fn to_jira_description(item: String) -> Result<String, JsError> {
    to_jira_description_inner(item).map_err(|e| JsError::new(&e))
}

/// `splitJiraDescription`.
fn split_jira_description_inner(description: String) -> Result<String, String> {
    let out = port::split_jira_description(description)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__splitJiraDescription")]
pub fn split_jira_description(description: String) -> Result<String, JsError> {
    split_jira_description_inner(description).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__rustAnythingWireOut")]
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

static S_AUTH_HEADER_0: wire::Schema = wire::Schema::Dyn;

/// `authHeader` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__authHeaderWire")]
pub fn auth_header_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let connection: serde_json::Value = wire::read_value(r, &S_AUTH_HEADER_0)?;
        let out = &port::auth_header(connection)?;
        w.string16(out);
        Ok(())
    })
}

static S_TO_ADF_OUT: wire::Schema = wire::Schema::Dyn;

/// `toAdf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toAdfWire")]
pub fn to_adf_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let out = &port::to_adf(text)?;
        wire::write_value(w, out, &S_TO_ADF_OUT)?;
        Ok(())
    })
}

static S_FROM_ADF_0: wire::Schema = wire::Schema::Dyn;

/// `fromAdf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__fromAdfWire")]
pub fn from_adf_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_FROM_ADF_0)?;
        let out = &port::from_adf(value)?;
        w.string16(out);
        Ok(())
    })
}

static S_TO_FIELD_0: wire::Schema = wire::Schema::Dyn;
static S_TO_FIELD_OUT: wire::Schema = wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    ("schemaType", wire::Schema::Str16),
    (
        "allowedValues",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("id", wire::Schema::Str16),
            ("value", wire::Schema::Str16),
        ])),
    ),
]);

/// `toField` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toFieldWire")]
pub fn to_field_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_TO_FIELD_0)?;
        let out = &port::to_field(raw)?;
        wire::write_value(w, out, &S_TO_FIELD_OUT)?;
        Ok(())
    })
}

static S_TO_JIRA_DESCRIPTION_0: wire::Schema = wire::Schema::Dyn;

/// `toJiraDescription` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__toJiraDescriptionWire")]
pub fn to_jira_description_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: serde_json::Value = wire::read_value(r, &S_TO_JIRA_DESCRIPTION_0)?;
        let out = &port::to_jira_description(item)?;
        w.string16(out);
        Ok(())
    })
}

static S_SPLIT_JIRA_DESCRIPTION_OUT: wire::Schema = wire::Schema::Obj(&[
    ("body", wire::Schema::Str16),
    ("criteria", wire::Schema::List(&wire::Schema::Str16)),
]);

/// `splitJiraDescription` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_jira_rs__splitJiraDescriptionWire")]
pub fn split_jira_description_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let description: String = r.string16()?;
        let out = &port::split_jira_description(description)?;
        wire::write_value(w, out, &S_SPLIT_JIRA_DESCRIPTION_OUT)?;
        Ok(())
    })
}
