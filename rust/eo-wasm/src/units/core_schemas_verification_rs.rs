//! `packages/core/src/schemas/verification.ts`: the bindings of rust/core-schemas-verification-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-schemas-verification-rs/src/port.rs"]
pub mod port;
#[path = "core_schemas_verification_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `saysWhatIsChecked`.
fn says_what_is_checked_inner(steps: String, verification: String) -> Result<bool, String> {
    let steps = crate::js::from_json(&steps)?;
    let verification = crate::js::from_json(&verification)?;
    let out = port::says_what_is_checked(steps, verification)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_verification_rs__saysWhatIsChecked")]
pub fn says_what_is_checked(steps: String, verification: String) -> Result<bool, JsError> {
    says_what_is_checked_inner(steps, verification).map_err(|e| JsError::new(&e))
}

/// `namesAnOwner`.
fn names_an_owner_inner(step: String, verification: String) -> Result<bool, String> {
    let step = crate::js::from_json(&step)?;
    let verification = crate::js::from_json(&verification)?;
    let out = port::names_an_owner(step, verification)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_verification_rs__namesAnOwner")]
pub fn names_an_owner(step: String, verification: String) -> Result<bool, JsError> {
    names_an_owner_inner(step, verification).map_err(|e| JsError::new(&e))
}

/// `verificationLine`.
fn verification_line_inner(step: String, verification: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let verification = crate::js::from_json(&verification)?;
    let out = port::verification_line(step, verification)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_schemas_verification_rs__verificationLine")]
pub fn verification_line(step: String, verification: String) -> Result<String, JsError> {
    verification_line_inner(step, verification).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__rustAnythingWireOut")]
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

static S_SAYS_WHAT_IS_CHECKED_0: wire::Schema = wire::Schema::Dyn;
static S_SAYS_WHAT_IS_CHECKED_1: wire::Schema = wire::Schema::Dyn;

/// `saysWhatIsChecked` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__saysWhatIsCheckedWire")]
pub fn says_what_is_checked_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let steps: Value = wire::read_value(r, &S_SAYS_WHAT_IS_CHECKED_0)?;
        let verification: Value = wire::read_value(r, &S_SAYS_WHAT_IS_CHECKED_1)?;
        let out = &port::says_what_is_checked(steps, verification)?;
        w.bool(*out);
        Ok(())
    })
}

static S_NAMES_AN_OWNER_0: wire::Schema = wire::Schema::Dyn;
static S_NAMES_AN_OWNER_1: wire::Schema = wire::Schema::Dyn;

/// `namesAnOwner` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__namesAnOwnerWire")]
pub fn names_an_owner_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Value = wire::read_value(r, &S_NAMES_AN_OWNER_0)?;
        let verification: Value = wire::read_value(r, &S_NAMES_AN_OWNER_1)?;
        let out = &port::names_an_owner(step, verification)?;
        w.bool(*out);
        Ok(())
    })
}

static S_VERIFICATION_LINE_0: wire::Schema = wire::Schema::Dyn;
static S_VERIFICATION_LINE_1: wire::Schema = wire::Schema::Dyn;

/// `verificationLine` over the binary wire.
#[wasm_bindgen(js_name = "core_schemas_verification_rs__verificationLineWire")]
pub fn verification_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Value = wire::read_value(r, &S_VERIFICATION_LINE_0)?;
        let verification: Value = wire::read_value(r, &S_VERIFICATION_LINE_1)?;
        let out = &port::verification_line(step, verification)?;
        w.string16(out);
        Ok(())
    })
}
