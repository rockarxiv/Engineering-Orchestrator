//! `apps/desktop/src/main/record/`: the bindings of rust/desktop-record-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-record-rs/src/port.rs"]
pub mod port;
#[path = "desktop_record_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `asRunCommand`.
fn as_run_command_inner(run: String, id: String, updated_at: f64) -> Result<String, String> {
    let run = crate::js::from_json(&run)?;
    let out = port::as_run_command(run, id, updated_at)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_record_rs__asRunCommand")]
pub fn as_run_command(run: String, id: String, updated_at: f64) -> Result<String, JsError> {
    as_run_command_inner(run, id, updated_at).map_err(|e| JsError::new(&e))
}

/// `runPatchFrom`.
fn run_patch_from_inner(command: String) -> Result<String, String> {
    let command = crate::js::from_json(&command)?;
    let out = port::run_patch_from(command)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_record_rs__runPatchFrom")]
pub fn run_patch_from(command: String) -> Result<String, JsError> {
    run_patch_from_inner(command).map_err(|e| JsError::new(&e))
}

/// `runCommandId`.
fn run_command_id_inner(run_id: String, status: String) -> Result<String, String> {
    let run_id = crate::js::from_json(&run_id)?;
    let out = port::run_command_id(run_id, status)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_record_rs__runCommandId")]
pub fn run_command_id(run_id: String, status: String) -> Result<String, JsError> {
    run_command_id_inner(run_id, status).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_record_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_record_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_record_rs__rustAnythingWireOut")]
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

static S_AS_RUN_COMMAND_0: wire::Schema = wire::Schema::Dyn;
static S_AS_RUN_COMMAND_OUT: wire::Schema = wire::Schema::Dyn;

/// `asRunCommand` over the binary wire.
#[wasm_bindgen(js_name = "desktop_record_rs__asRunCommandWire")]
pub fn as_run_command_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let run: serde_json::Value = wire::read_value(r, &S_AS_RUN_COMMAND_0)?;
        let id: String = r.string16()?;
        let updated_at: f64 = r.f64()?;
        let out = &port::as_run_command(run, id, updated_at)?;
        wire::write_value(w, out, &S_AS_RUN_COMMAND_OUT)?;
        Ok(())
    })
}

static S_RUN_PATCH_FROM_0: wire::Schema = wire::Schema::Dyn;
static S_RUN_PATCH_FROM_OUT: wire::Schema = wire::Schema::Obj(&[
    ("status", wire::Schema::Dyn),
    ("startedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("endedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("error", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "result",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    (
        "checks",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Str16),
            ("passed", wire::Schema::Bool),
            ("describes", wire::Schema::Str16),
        ]))),
    ),
    (
        "verification",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Dyn)),
    ),
    ("tokensIn", wire::Schema::OptJs(&wire::Schema::Num)),
    ("tokensOut", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheReadTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("cacheWriteTokens", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turns", wire::Schema::OptJs(&wire::Schema::Num)),
    ("turnsScope", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("costCents", wire::Schema::OptJs(&wire::Schema::Num)),
    ("interruption", wire::Schema::Dyn),
    ("updatedAt", wire::Schema::Num),
]);

/// `runPatchFrom` over the binary wire.
#[wasm_bindgen(js_name = "desktop_record_rs__runPatchFromWire")]
pub fn run_patch_from_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let command: serde_json::Value = wire::read_value(r, &S_RUN_PATCH_FROM_0)?;
        let out = &port::run_patch_from(command)?;
        wire::write_value(w, out, &S_RUN_PATCH_FROM_OUT)?;
        Ok(())
    })
}

static S_RUN_COMMAND_ID_0: wire::Schema = wire::Schema::Dyn;

/// `runCommandId` over the binary wire.
#[wasm_bindgen(js_name = "desktop_record_rs__runCommandIdWire")]
pub fn run_command_id_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let run_id: serde_json::Value = wire::read_value(r, &S_RUN_COMMAND_ID_0)?;
        let status: String = r.string16()?;
        let out = &port::run_command_id(run_id, status)?;
        w.string16(out);
        Ok(())
    })
}
