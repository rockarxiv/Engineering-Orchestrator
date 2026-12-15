//! `packages/core/src/turn-steps.ts`: the bindings of rust/core-turn-steps-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-turn-steps-rs/src/port.rs"]
pub mod port;
#[path = "core_turn_steps_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `turnStepsOf`.
fn turn_steps_of_inner(events: String) -> Result<String, String> {
    let events = crate::js::from_json(&events)?;
    let out = port::turn_steps_of(events)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_turn_steps_rs__turnStepsOf")]
pub fn turn_steps_of(events: String) -> Result<String, JsError> {
    turn_steps_of_inner(events).map_err(|e| JsError::new(&e))
}

/// `answerArgsOf`.
fn answer_args_of_inner(events: String) -> Result<String, String> {
    let events = crate::js::from_json(&events)?;
    let out = port::answer_args_of(events)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_turn_steps_rs__answerArgsOf")]
pub fn answer_args_of(events: String) -> Result<String, JsError> {
    answer_args_of_inner(events).map_err(|e| JsError::new(&e))
}

/// `isAnswerTool`.
fn is_answer_tool_inner(name: String) -> Result<bool, String> {
    let out = port::is_answer_tool(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_turn_steps_rs__isAnswerTool")]
pub fn is_answer_tool(name: String) -> Result<bool, JsError> {
    is_answer_tool_inner(name).map_err(|e| JsError::new(&e))
}

/// `toolLabel`.
fn tool_label_inner(name: String, args: String) -> Result<String, String> {
    let args = crate::js::from_json(&args)?;
    let out = port::tool_label(name, args)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_turn_steps_rs__toolLabel")]
pub fn tool_label(name: String, args: String) -> Result<String, JsError> {
    tool_label_inner(name, args).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_turn_steps_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_turn_steps_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_turn_steps_rs__rustAnythingWireOut")]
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

static S_TURN_STEPS_OF_0: wire::Schema = wire::Schema::Dyn;
static S_TURN_STEPS_OF_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `turnStepsOf` over the binary wire.
#[wasm_bindgen(js_name = "core_turn_steps_rs__turnStepsOfWire")]
pub fn turn_steps_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let events: Value = wire::read_value(r, &S_TURN_STEPS_OF_0)?;
        let out = &port::turn_steps_of(events)?;
        wire::write_value(w, out, &S_TURN_STEPS_OF_OUT)?;
        Ok(())
    })
}

static S_ANSWER_ARGS_OF_0: wire::Schema = wire::Schema::Dyn;
static S_ANSWER_ARGS_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `answerArgsOf` over the binary wire.
#[wasm_bindgen(js_name = "core_turn_steps_rs__answerArgsOfWire")]
pub fn answer_args_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let events: Value = wire::read_value(r, &S_ANSWER_ARGS_OF_0)?;
        let out = &port::answer_args_of(events)?;
        wire::write_value(w, out, &S_ANSWER_ARGS_OF_OUT)?;
        Ok(())
    })
}

static S_TOOL_LABEL_1: wire::Schema = wire::Schema::Dyn;
static S_TOOL_LABEL_OUT: wire::Schema = wire::Schema::Str16;

/// `toolLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_turn_steps_rs__toolLabelWire")]
pub fn tool_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let args: Value = wire::read_value(r, &S_TOOL_LABEL_1)?;
        let out = &port::tool_label(name, args)?;
        wire::write_value(w, out, &S_TOOL_LABEL_OUT)?;
        Ok(())
    })
}
