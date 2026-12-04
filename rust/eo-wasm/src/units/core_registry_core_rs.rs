//! `packages/core/src/registry/core.ts`: the bindings of rust/core-registry-core-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-registry-core-rs/src/port.rs"]
pub mod port;
#[path = "core_registry_core_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `coreBuiltins`.
fn core_builtins_inner() -> Result<String, String> {
    let out = port::core_builtins()?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_registry_core_rs__coreBuiltins")]
pub fn core_builtins() -> Result<String, JsError> {
    core_builtins_inner().map_err(|e| JsError::new(&e))
}

/// `isCoreBuiltin`.
fn is_core_builtin_inner(action: Option<String>) -> Result<bool, String> {
    let out = port::is_core_builtin(action)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_registry_core_rs__isCoreBuiltin")]
pub fn is_core_builtin(action: Option<String>) -> Result<bool, JsError> {
    is_core_builtin_inner(action).map_err(|e| JsError::new(&e))
}

/// `parseZonedDateTime`.
fn parse_zoned_date_time_inner(text: String) -> Result<String, String> {
    let out = port::parse_zoned_date_time(text)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_registry_core_rs__parseZonedDateTime")]
pub fn parse_zoned_date_time(text: String) -> Result<String, JsError> {
    parse_zoned_date_time_inner(text).map_err(|e| JsError::new(&e))
}

/// `waitUntilMoment`.
fn wait_until_moment_inner(inputs: String, spec: String) -> Result<String, String> {
    let inputs = crate::js::from_json(&inputs)?;
    let spec = crate::js::from_json(&spec)?;
    let out = port::wait_until_moment(inputs, spec)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_registry_core_rs__waitUntilMoment")]
pub fn wait_until_moment(inputs: String, spec: String) -> Result<String, JsError> {
    wait_until_moment_inner(inputs, spec).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_registry_core_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_registry_core_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_registry_core_rs__rustAnythingWireOut")]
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

/// `coreBuiltins` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_core_rs__coreBuiltinsWire")]
pub fn core_builtins_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |_r, w| {
        let out = &port::core_builtins()?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_PARSE_ZONED_DATE_TIME_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Num);

/// `parseZonedDateTime` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_core_rs__parseZonedDateTimeWire")]
pub fn parse_zoned_date_time_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let out = &port::parse_zoned_date_time(text)?;
        wire::write_value(w, out, &S_PARSE_ZONED_DATE_TIME_OUT)?;
        Ok(())
    })
}

static S_WAIT_UNTIL_MOMENT_0: wire::Schema = wire::Schema::Dyn;
static S_WAIT_UNTIL_MOMENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `waitUntilMoment` over the binary wire.
#[wasm_bindgen(js_name = "core_registry_core_rs__waitUntilMomentWire")]
pub fn wait_until_moment_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let inputs: Value = wire::read_value(r, &S_WAIT_UNTIL_MOMENT_0)?;
        let spec: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::wait_until_moment(inputs, spec)?;
        wire::write_value(w, out, &S_WAIT_UNTIL_MOMENT_OUT)?;
        Ok(())
    })
}
