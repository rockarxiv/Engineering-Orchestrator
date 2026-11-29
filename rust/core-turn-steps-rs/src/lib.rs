//! JS bindings for `packages/core/src/turn-steps.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `turnStepsOf`.
fn turn_steps_of_inner(events: String) -> Result<String, String> {
    let events = crate::js::from_json(&events)?;
    let out = port::turn_steps_of(events)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "turnStepsOf")]
pub fn turn_steps_of(events: String) -> Result<String, JsError> {
    turn_steps_of_inner(events).map_err(|e| JsError::new(&e))
}

/// `answerArgsOf`.
fn answer_args_of_inner(events: String) -> Result<String, String> {
    let events = crate::js::from_json(&events)?;
    let out = port::answer_args_of(events)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "answerArgsOf")]
pub fn answer_args_of(events: String) -> Result<String, JsError> {
    answer_args_of_inner(events).map_err(|e| JsError::new(&e))
}

/// `isAnswerTool`.
fn is_answer_tool_inner(name: String) -> Result<bool, String> {
    let out = port::is_answer_tool(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isAnswerTool")]
pub fn is_answer_tool(name: String) -> Result<bool, JsError> {
    is_answer_tool_inner(name).map_err(|e| JsError::new(&e))
}

/// `toolLabel`.
fn tool_label_inner(name: String, args: String) -> Result<String, String> {
    let args = crate::js::from_json(&args)?;
    let out = port::tool_label(name, args)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "toolLabel")]
pub fn tool_label(name: String, args: String) -> Result<String, JsError> {
    tool_label_inner(name, args).map_err(|e| JsError::new(&e))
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

static S_TURN_STEPS_OF_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("seq", wire::Schema::Num),
    ("type", wire::Schema::Str16),
    ("payload", wire::Schema::Dyn),
]));
static S_TURN_STEPS_OF_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `turnStepsOf` over the binary wire.
#[wasm_bindgen(js_name = "turnStepsOfWire")]
pub fn turn_steps_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let events: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_TURN_STEPS_OF_0.inner()))?;
        let out = &port::turn_steps_of(events)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_TURN_STEPS_OF_OUT.inner())?;
        }
        Ok(())
    })
}

static S_ANSWER_ARGS_OF_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("type", wire::Schema::Str16),
    ("payload", wire::Schema::Dyn),
]));
static S_ANSWER_ARGS_OF_OUT: wire::Schema = wire::Schema::Dyn;

/// `answerArgsOf` over the binary wire.
#[wasm_bindgen(js_name = "answerArgsOfWire")]
pub fn answer_args_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let events: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_ANSWER_ARGS_OF_0.inner()))?;
        let out = &port::answer_args_of(events)?;
        wire::write_value(w, out, &S_ANSWER_ARGS_OF_OUT)?;
        Ok(())
    })
}

static S_TOOL_LABEL_1: wire::Schema = wire::Schema::Dyn;

/// `toolLabel` over the binary wire.
#[wasm_bindgen(js_name = "toolLabelWire")]
pub fn tool_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let args: serde_json::Value = wire::read_value(r, &S_TOOL_LABEL_1)?;
        let out = &port::tool_label(name, args)?;
        w.string16(out);
        Ok(())
    })
}
