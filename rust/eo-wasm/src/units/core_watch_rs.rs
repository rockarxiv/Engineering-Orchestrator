//! `packages/core/src/watch.ts`: the bindings of rust/core-watch-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-watch-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-watch-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `watchNeverGivesUp`.
fn watch_never_gives_up_inner(watch: String) -> Result<bool, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::watch_never_gives_up(watch)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchNeverGivesUp")]
pub fn watch_never_gives_up(watch: String) -> Result<bool, JsError> {
    watch_never_gives_up_inner(watch).map_err(|e| JsError::new(&e))
}

/// `settledWatch`.
fn settled_watch_inner(watch: String) -> Result<String, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::settled_watch(watch)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_watch_rs__settledWatch")]
pub fn settled_watch(watch: String) -> Result<String, JsError> {
    settled_watch_inner(watch).map_err(|e| JsError::new(&e))
}

/// `watchFindingsProblem`.
fn watch_findings_problem_inner(findings: String) -> Result<String, String> {
    let findings = crate::js::from_json(&findings)?;
    let out = port::watch_findings_problem(findings)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchFindingsProblem")]
pub fn watch_findings_problem(findings: String) -> Result<String, JsError> {
    watch_findings_problem_inner(findings).map_err(|e| JsError::new(&e))
}

/// `watchDurationWords`.
fn watch_duration_words_inner(ms: f64) -> Result<String, String> {
    let out = port::watch_duration_words(ms)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchDurationWords")]
pub fn watch_duration_words(ms: f64) -> Result<String, JsError> {
    watch_duration_words_inner(ms).map_err(|e| JsError::new(&e))
}

/// `watchIntervalWords`.
fn watch_interval_words_inner(every_minutes: f64) -> Result<String, String> {
    let out = port::watch_interval_words(every_minutes)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchIntervalWords")]
pub fn watch_interval_words(every_minutes: f64) -> Result<String, JsError> {
    watch_interval_words_inner(every_minutes).map_err(|e| JsError::new(&e))
}

/// `watchGiveUpWords`.
fn watch_give_up_words_inner(watch: String) -> Result<String, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::watch_give_up_words(watch)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchGiveUpWords")]
pub fn watch_give_up_words(watch: String) -> Result<String, JsError> {
    watch_give_up_words_inner(watch).map_err(|e| JsError::new(&e))
}

/// `watchLine`.
fn watch_line_inner(step: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let out = port::watch_line(step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_watch_rs__watchLine")]
pub fn watch_line(step: String) -> Result<String, JsError> {
    watch_line_inner(step).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_watch_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_watch_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_watch_rs__rustAnythingWireOut")]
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

static S_WATCH_NEVER_GIVES_UP_0: wire::Schema = wire::Schema::Dyn;

/// `watchNeverGivesUp` over the binary wire.
#[wasm_bindgen(js_name = "core_watch_rs__watchNeverGivesUpWire")]
pub fn watch_never_gives_up_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_WATCH_NEVER_GIVES_UP_0)?;
        let out = &port::watch_never_gives_up(watch)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SETTLED_WATCH_0: wire::Schema = wire::Schema::Dyn;
static S_SETTLED_WATCH_OUT: wire::Schema = wire::Schema::Dyn;

/// `settledWatch` over the binary wire.
#[wasm_bindgen(js_name = "core_watch_rs__settledWatchWire")]
pub fn settled_watch_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_SETTLED_WATCH_0)?;
        let out = &port::settled_watch(watch)?;
        wire::write_value(w, out, &S_SETTLED_WATCH_OUT)?;
        Ok(())
    })
}

static S_WATCH_FINDINGS_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_WATCH_FINDINGS_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `watchFindingsProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_watch_rs__watchFindingsProblemWire")]
pub fn watch_findings_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let findings: Value = wire::read_value(r, &S_WATCH_FINDINGS_PROBLEM_0)?;
        let out = &port::watch_findings_problem(findings)?;
        wire::write_value(w, out, &S_WATCH_FINDINGS_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_WATCH_GIVE_UP_WORDS_0: wire::Schema = wire::Schema::Dyn;

/// `watchGiveUpWords` over the binary wire.
#[wasm_bindgen(js_name = "core_watch_rs__watchGiveUpWordsWire")]
pub fn watch_give_up_words_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_WATCH_GIVE_UP_WORDS_0)?;
        let out = &port::watch_give_up_words(watch)?;
        w.string16(out);
        Ok(())
    })
}

static S_WATCH_LINE_0: wire::Schema = wire::Schema::Dyn;
static S_WATCH_LINE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `watchLine` over the binary wire.
#[wasm_bindgen(js_name = "core_watch_rs__watchLineWire")]
pub fn watch_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Value = wire::read_value(r, &S_WATCH_LINE_0)?;
        let out = &port::watch_line(step)?;
        wire::write_value(w, out, &S_WATCH_LINE_OUT)?;
        Ok(())
    })
}
