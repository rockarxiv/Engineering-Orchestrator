//! `packages/core/src/deprecations.ts`: the bindings of rust/core-deprecations-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-deprecations-rs/src/port.rs"]
pub mod port;
#[path = "core_deprecations_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `deprecationNotice`.
fn deprecation_notice_inner(replacement: String) -> Result<String, String> {
    let out = port::deprecation_notice(replacement)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__deprecationNotice")]
pub fn deprecation_notice(replacement: String) -> Result<String, JsError> {
    deprecation_notice_inner(replacement).map_err(|e| JsError::new(&e))
}

/// `replacementToolName`.
fn replacement_tool_name_inner(name: String) -> Result<String, String> {
    let out = port::replacement_tool_name(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__replacementToolName")]
pub fn replacement_tool_name(name: String) -> Result<String, JsError> {
    replacement_tool_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `deprecatedToolName`.
fn deprecated_tool_name_inner(replacement: String) -> Result<String, String> {
    let out = port::deprecated_tool_name(replacement)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedToolName")]
pub fn deprecated_tool_name(replacement: String) -> Result<String, JsError> {
    deprecated_tool_name_inner(replacement).map_err(|e| JsError::new(&e))
}

/// `canonicalToolName`.
fn canonical_tool_name_inner(name: String) -> Result<String, String> {
    let out = port::canonical_tool_name(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__canonicalToolName")]
pub fn canonical_tool_name(name: String) -> Result<String, JsError> {
    canonical_tool_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `deprecatedToolNamesIn`.
fn deprecated_tool_names_in_inner(names: Vec<String>) -> Result<Vec<String>, String> {
    let out = port::deprecated_tool_names_in(names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedToolNamesIn")]
pub fn deprecated_tool_names_in(names: Vec<String>) -> Result<Vec<String>, JsError> {
    deprecated_tool_names_in_inner(names).map_err(|e| JsError::new(&e))
}

/// `withAliasedToolNames`.
fn with_aliased_tool_names_inner(names: Vec<String>) -> Result<Vec<String>, String> {
    let out = port::with_aliased_tool_names(names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__withAliasedToolNames")]
pub fn with_aliased_tool_names(names: Vec<String>) -> Result<Vec<String>, JsError> {
    with_aliased_tool_names_inner(names).map_err(|e| JsError::new(&e))
}

/// `aliasNotice`.
fn alias_notice_inner(subject: String, retired: bool) -> Result<String, String> {
    let out = port::alias_notice(subject, retired)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__aliasNotice")]
pub fn alias_notice(subject: String, retired: bool) -> Result<String, JsError> {
    alias_notice_inner(subject, retired).map_err(|e| JsError::new(&e))
}

/// `aliasRetirementReached`.
fn alias_retirement_reached_inner(version: String) -> Result<bool, String> {
    let out = port::alias_retirement_reached(version)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__aliasRetirementReached")]
pub fn alias_retirement_reached(version: String) -> Result<bool, JsError> {
    alias_retirement_reached_inner(version).map_err(|e| JsError::new(&e))
}

/// `deprecatedToolsNamedIn`.
fn deprecated_tools_named_in_inner(text: String) -> Result<String, String> {
    let out = port::deprecated_tools_named_in(text)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedToolsNamedIn")]
pub fn deprecated_tools_named_in(text: String) -> Result<String, JsError> {
    deprecated_tools_named_in_inner(text).map_err(|e| JsError::new(&e))
}

/// `deprecatedContextMethodsCalledIn`.
fn deprecated_context_methods_called_in_inner(code: String) -> Result<String, String> {
    let out = port::deprecated_context_methods_called_in(code)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedContextMethodsCalledIn")]
pub fn deprecated_context_methods_called_in(code: String) -> Result<String, JsError> {
    deprecated_context_methods_called_in_inner(code).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_deprecations_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_deprecations_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_deprecations_rs__rustAnythingWireOut")]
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

static S_REPLACEMENT_TOOL_NAME_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `replacementToolName` over the binary wire.
#[wasm_bindgen(js_name = "core_deprecations_rs__replacementToolNameWire")]
pub fn replacement_tool_name_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::replacement_tool_name(name)?;
        wire::write_value(w, out, &S_REPLACEMENT_TOOL_NAME_OUT)?;
        Ok(())
    })
}

static S_DEPRECATED_TOOL_NAME_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `deprecatedToolName` over the binary wire.
#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedToolNameWire")]
pub fn deprecated_tool_name_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let replacement: String = r.string16()?;
        let out = &port::deprecated_tool_name(replacement)?;
        wire::write_value(w, out, &S_DEPRECATED_TOOL_NAME_OUT)?;
        Ok(())
    })
}

static S_DEPRECATED_TOOLS_NAMED_IN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("deprecated", wire::Schema::Str16),
    ("replacement", wire::Schema::Str16),
    ("server", wire::Schema::Str16),
]));

/// `deprecatedToolsNamedIn` over the binary wire.
#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedToolsNamedInWire")]
pub fn deprecated_tools_named_in_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let out = &port::deprecated_tools_named_in(text)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_DEPRECATED_TOOLS_NAMED_IN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_DEPRECATED_CONTEXT_METHODS_CALLED_IN_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::Obj(&[
        ("deprecated", wire::Schema::Str16),
        ("replacement", wire::Schema::Str16),
        ("server", wire::Schema::Str16),
    ]));

/// `deprecatedContextMethodsCalledIn` over the binary wire.
#[wasm_bindgen(js_name = "core_deprecations_rs__deprecatedContextMethodsCalledInWire")]
pub fn deprecated_context_methods_called_in_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let code: String = r.string16()?;
        let out = &port::deprecated_context_methods_called_in(code)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_DEPRECATED_CONTEXT_METHODS_CALLED_IN_OUT.inner())?;
        }
        Ok(())
    })
}
