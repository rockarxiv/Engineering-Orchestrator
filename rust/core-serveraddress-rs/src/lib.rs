//! JS bindings for `packages/core/src/serverAddress.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `addressHost`.
fn address_host_inner(url: String) -> Result<String, String> {
    let out = port::address_host(url)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "addressHost")]
pub fn address_host(url: String) -> Result<String, JsError> {
    address_host_inner(url).map_err(|e| JsError::new(&e))
}

/// `isLoopbackHost`.
fn is_loopback_host_inner(host: String) -> Result<bool, String> {
    let out = port::is_loopback_host(host)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isLoopbackHost")]
pub fn is_loopback_host(host: String) -> Result<bool, JsError> {
    is_loopback_host_inner(host).map_err(|e| JsError::new(&e))
}

/// `serverAddressFault`.
fn server_address_fault_inner(address: String) -> Result<String, String> {
    let out = port::server_address_fault(address)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "serverAddressFault")]
pub fn server_address_fault(address: String) -> Result<String, JsError> {
    server_address_fault_inner(address).map_err(|e| JsError::new(&e))
}

/// `serverAddressProblem`.
fn server_address_problem_inner(fault: String) -> Result<String, String> {
    let fault = crate::js::from_json(&fault)?;
    let out = port::server_address_problem(fault)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "serverAddressProblem")]
pub fn server_address_problem(fault: String) -> Result<String, JsError> {
    server_address_problem_inner(fault).map_err(|e| JsError::new(&e))
}

/// `serverAddressRefusal`.
fn server_address_refusal_inner(address: String) -> Result<String, String> {
    let out = port::server_address_refusal(address)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "serverAddressRefusal")]
pub fn server_address_refusal(address: String) -> Result<String, JsError> {
    server_address_refusal_inner(address).map_err(|e| JsError::new(&e))
}

/// `normalizeServerAddress`.
fn normalize_server_address_inner(address: String) -> Result<String, String> {
    let out = port::normalize_server_address(address)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "normalizeServerAddress")]
pub fn normalize_server_address(address: String) -> Result<String, JsError> {
    normalize_server_address_inner(address).map_err(|e| JsError::new(&e))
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

static S_SERVER_ADDRESS_FAULT_OUT: wire::Schema = wire::Schema::Dyn;

/// `serverAddressFault` over the binary wire.
#[wasm_bindgen(js_name = "serverAddressFaultWire")]
pub fn server_address_fault_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let address: String = r.string16()?;
        let out = &port::server_address_fault(address)?;
        wire::write_value(w, out, &S_SERVER_ADDRESS_FAULT_OUT)?;
        Ok(())
    })
}

static S_SERVER_ADDRESS_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_SERVER_ADDRESS_PROBLEM_OUT: wire::Schema = wire::Schema::Str16;

/// `serverAddressProblem` over the binary wire.
#[wasm_bindgen(js_name = "serverAddressProblemWire")]
pub fn server_address_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let fault: Value = wire::read_value(r, &S_SERVER_ADDRESS_PROBLEM_0)?;
        let out = &port::server_address_problem(fault)?;
        wire::write_value(w, out, &S_SERVER_ADDRESS_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_SERVER_ADDRESS_REFUSAL_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `serverAddressRefusal` over the binary wire.
#[wasm_bindgen(js_name = "serverAddressRefusalWire")]
pub fn server_address_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let address: String = r.string16()?;
        let out = &port::server_address_refusal(address)?;
        wire::write_value(w, out, &S_SERVER_ADDRESS_REFUSAL_OUT)?;
        Ok(())
    })
}
