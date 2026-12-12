//! `apps/desktop/src/main/packs/developer/repositoryIntelligence/`: the bindings of rust/desktop-packs-developer-repositoryintelligence-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-packs-developer-repositoryintelligence-rs/src/port.rs"]
pub mod port;
#[path = "desktop_packs_developer_repositoryintelligence_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `invocationsIn`.
fn invocations_in_inner(command: String) -> Result<String, String> {
    let out = port::invocations_in(command)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__invocationsIn")]
pub fn invocations_in(command: String) -> Result<String, JsError> {
    invocations_in_inner(command).map_err(|e| JsError::new(&e))
}

/// `broadSearchInCommand`.
fn broad_search_in_command_inner(command: String, root: Option<String>) -> Result<String, String> {
    let out = port::broad_search_in_command(command, root)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__broadSearchInCommand")]
pub fn broad_search_in_command(command: String, root: Option<String>) -> Result<String, JsError> {
    broad_search_in_command_inner(command, root).map_err(|e| JsError::new(&e))
}

/// `broadSearchIn`.
fn broad_search_in_inner(candidate: String, root: Option<String>) -> Result<String, String> {
    let candidate = crate::js::from_json(&candidate)?;
    let out = port::broad_search_in(candidate, root)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__broadSearchIn")]
pub fn broad_search_in(candidate: String, root: Option<String>) -> Result<String, JsError> {
    broad_search_in_inner(candidate, root).map_err(|e| JsError::new(&e))
}

/// `isIndexToolName`.
fn is_index_tool_name_inner(name: String) -> Result<bool, String> {
    let out = port::is_index_tool_name(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__isIndexToolName")]
pub fn is_index_tool_name(name: String) -> Result<bool, JsError> {
    is_index_tool_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `toolCallKind`.
fn tool_call_kind_inner(name: String, args: String) -> Result<String, String> {
    let args = crate::js::from_json(&args)?;
    let out = port::tool_call_kind(name, args)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__toolCallKind")]
pub fn tool_call_kind(name: String, args: String) -> Result<String, JsError> {
    tool_call_kind_inner(name, args).map_err(|e| JsError::new(&e))
}

/// `isIndexAnswerableSearch`.
fn is_index_answerable_search_inner(name: String, args: String) -> Result<bool, String> {
    let args = crate::js::from_json(&args)?;
    let out = port::is_index_answerable_search(name, args)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__isIndexAnswerableSearch")]
pub fn is_index_answerable_search(name: String, args: String) -> Result<bool, JsError> {
    is_index_answerable_search_inner(name, args).map_err(|e| JsError::new(&e))
}

/// `measureRun`.
fn measure_run_inner(run: String) -> Result<String, String> {
    let run = crate::js::from_json(&run)?;
    let out = port::measure_run(run)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__measureRun")]
pub fn measure_run(run: String) -> Result<String, JsError> {
    measure_run_inner(run).map_err(|e| JsError::new(&e))
}

/// `measureItem`.
fn measure_item_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::measure_item(item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__measureItem")]
pub fn measure_item(item: String) -> Result<String, JsError> {
    measure_item_inner(item).map_err(|e| JsError::new(&e))
}

/// `spreadOf`.
fn spread_of_inner(values: Vec<f64>) -> Result<String, String> {
    let out = port::spread_of(values)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__spreadOf")]
pub fn spread_of(values: Vec<f64>) -> Result<String, JsError> {
    spread_of_inner(values).map_err(|e| JsError::new(&e))
}

/// `difference`.
fn difference_inner(
    label: String,
    unit: String,
    on_values: Vec<f64>,
    off_values: Vec<f64>,
) -> Result<String, String> {
    let out = port::difference(label, unit, on_values, off_values)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__difference")]
pub fn difference(
    label: String,
    unit: String,
    on_values: Vec<f64>,
    off_values: Vec<f64>,
) -> Result<String, JsError> {
    difference_inner(label, unit, on_values, off_values).map_err(|e| JsError::new(&e))
}

/// `compare`.
fn compare_inner(items: String) -> Result<String, String> {
    let items = crate::js::from_json(&items)?;
    let out = port::compare(items)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__compare")]
pub fn compare(items: String) -> Result<String, JsError> {
    compare_inner(items).map_err(|e| JsError::new(&e))
}

/// `indexCostOf`.
fn index_cost_of_inner(items: String) -> Result<String, String> {
    let items = crate::js::from_json(&items)?;
    let out = port::index_cost_of(items)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__indexCostOf")]
pub fn index_cost_of(items: String) -> Result<String, JsError> {
    index_cost_of_inner(items).map_err(|e| JsError::new(&e))
}

/// `sayable`.
fn sayable_inner(reason: String, fallback: String) -> Result<String, String> {
    let out = port::sayable(reason, fallback)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__sayable")]
pub fn sayable(reason: String, fallback: String) -> Result<String, JsError> {
    sayable_inner(reason, fallback).map_err(|e| JsError::new(&e))
}

/// `canTransitionIndex`.
fn can_transition_index_inner(from: String, to: String) -> Result<bool, String> {
    let from = crate::js::from_json(&from)?;
    let to = crate::js::from_json(&to)?;
    let out = port::can_transition_index(from, to)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__canTransitionIndex")]
pub fn can_transition_index(from: String, to: String) -> Result<bool, JsError> {
    can_transition_index_inner(from, to).map_err(|e| JsError::new(&e))
}

/// `refuseIndexTransition`.
fn refuse_index_transition_inner(from: String, to: String) -> Result<String, String> {
    let from = crate::js::from_json(&from)?;
    let to = crate::js::from_json(&to)?;
    let out = port::refuse_index_transition(from, to)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__refuseIndexTransition")]
pub fn refuse_index_transition(from: String, to: String) -> Result<String, JsError> {
    refuse_index_transition_inner(from, to).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__rustAnythingWireOut")]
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

static S_INVOCATIONS_IN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("args", wire::Schema::List(&wire::Schema::Str16)),
]));

/// `invocationsIn` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__invocationsInWire")]
pub fn invocations_in_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let command: String = r.string16()?;
        let out = &port::invocations_in(command)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_INVOCATIONS_IN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_BROAD_SEARCH_IN_COMMAND_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("kind", wire::Schema::Str16),
    ("needle", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("within", wire::Schema::List(&wire::Schema::Str16)),
]));

/// `broadSearchInCommand` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__broadSearchInCommandWire")]
pub fn broad_search_in_command_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let command: String = r.string16()?;
        let root: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::broad_search_in_command(command, root)?;
        wire::write_value(w, out, &S_BROAD_SEARCH_IN_COMMAND_OUT)?;
        Ok(())
    })
}

static S_BROAD_SEARCH_IN_0: wire::Schema = wire::Schema::Dyn;
static S_BROAD_SEARCH_IN_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("kind", wire::Schema::Str16),
    ("needle", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("within", wire::Schema::List(&wire::Schema::Str16)),
]));

/// `broadSearchIn` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__broadSearchInWire")]
pub fn broad_search_in_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let candidate: Value = wire::read_value(r, &S_BROAD_SEARCH_IN_0)?;
        let root: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::broad_search_in(candidate, root)?;
        wire::write_value(w, out, &S_BROAD_SEARCH_IN_OUT)?;
        Ok(())
    })
}

static S_TOOL_CALL_KIND_1: wire::Schema = wire::Schema::Dyn;

/// `toolCallKind` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__toolCallKindWire")]
pub fn tool_call_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let args: Value = wire::read_value(r, &S_TOOL_CALL_KIND_1)?;
        let out = &port::tool_call_kind(name, args)?;
        w.string16(out);
        Ok(())
    })
}

static S_IS_INDEX_ANSWERABLE_SEARCH_1: wire::Schema = wire::Schema::Dyn;

/// `isIndexAnswerableSearch` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__isIndexAnswerableSearchWire")]
pub fn is_index_answerable_search_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let args: Value = wire::read_value(r, &S_IS_INDEX_ANSWERABLE_SEARCH_1)?;
        let out = &port::is_index_answerable_search(name, args)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MEASURE_RUN_0: wire::Schema = wire::Schema::Dyn;
static S_MEASURE_RUN_OUT: wire::Schema = wire::Schema::Obj(&[
    ("runId", wire::Schema::Str16),
    ("action", wire::Schema::Str16),
    ("indexAttached", wire::Schema::Bool),
    ("calls", wire::Schema::Map16(&wire::Schema::Num)),
    ("answerableSearches", wire::Schema::Num),
    ("indexTools", wire::Schema::Dyn),
    ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("firstEditSeq", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "callsBeforeFirstEdit",
        wire::Schema::Map16(&wire::Schema::Num),
    ),
    ("interceptions", wire::Schema::Num),
    ("interceptionsTakenUp", wire::Schema::Num),
    ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
    (
        "total",
        wire::Schema::Obj(&[
            ("tokensIn", wire::Schema::Num),
            ("tokensOut", wire::Schema::Num),
            ("costCents", wire::Schema::Num),
        ]),
    ),
    (
        "spendBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("tokensIn", wire::Schema::Num),
            ("tokensOut", wire::Schema::Num),
            ("costCents", wire::Schema::Num),
        ])),
    ),
]);

/// `measureRun` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__measureRunWire")]
pub fn measure_run_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let run: Value = wire::read_value(r, &S_MEASURE_RUN_0)?;
        let out = &port::measure_run(run)?;
        wire::write_value(w, out, &S_MEASURE_RUN_OUT)?;
        Ok(())
    })
}

static S_MEASURE_ITEM_0: wire::Schema = wire::Schema::Dyn;
static S_MEASURE_ITEM_OUT: wire::Schema = wire::Schema::Obj(&[
    ("key", wire::Schema::Str16),
    ("arm", wire::Schema::Str16),
    ("runs", wire::Schema::Num),
    ("agentRuns", wire::Schema::Num),
    ("calls", wire::Schema::Map16(&wire::Schema::Num)),
    ("answerableSearches", wire::Schema::Num),
    ("indexTools", wire::Schema::Dyn),
    ("interceptions", wire::Schema::Num),
    ("interceptionsTakenUp", wire::Schema::Num),
    ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
    (
        "callsBeforeFirstEdit",
        wire::Schema::Map16(&wire::Schema::Num),
    ),
    ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "workingMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "elapsedMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "spendBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            (
                "atLeast",
                wire::Schema::Obj(&[
                    ("tokensIn", wire::Schema::Dyn),
                    ("tokensOut", wire::Schema::Dyn),
                    ("costCents", wire::Schema::Dyn),
                ]),
            ),
            (
                "atMost",
                wire::Schema::Obj(&[
                    ("tokensIn", wire::Schema::Dyn),
                    ("tokensOut", wire::Schema::Dyn),
                    ("costCents", wire::Schema::Dyn),
                ]),
            ),
            ("exact", wire::Schema::Bool),
        ])),
    ),
    (
        "total",
        wire::Schema::Obj(&[
            ("tokensIn", wire::Schema::Num),
            ("tokensOut", wire::Schema::Num),
            ("costCents", wire::Schema::Num),
        ]),
    ),
    (
        "index",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("status", wire::Schema::Str16),
            (
                "lastIndexDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncChangedFiles",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            ("indexSizeBytes", wire::Schema::OptJs(&wire::Schema::Num)),
        ])),
    ),
]);

/// `measureItem` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__measureItemWire")]
pub fn measure_item_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_MEASURE_ITEM_0)?;
        let out = &port::measure_item(item)?;
        wire::write_value(w, out, &S_MEASURE_ITEM_OUT)?;
        Ok(())
    })
}

static S_SPREAD_OF_OUT: wire::Schema = wire::Schema::Obj(&[
    ("n", wire::Schema::Num),
    ("total", wire::Schema::Num),
    ("mean", wire::Schema::Num),
    ("median", wire::Schema::Num),
    ("min", wire::Schema::Num),
    ("max", wire::Schema::Num),
]);

/// `spreadOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__spreadOfWire")]
pub fn spread_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let values: Vec<f64> = r.list(|r| r.f64())?;
        let out = &port::spread_of(values)?;
        wire::write_value(w, out, &S_SPREAD_OF_OUT)?;
        Ok(())
    })
}

static S_DIFFERENCE_OUT: wire::Schema = wire::Schema::Obj(&[
    ("label", wire::Schema::Str16),
    ("unit", wire::Schema::Str16),
    (
        "on",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    (
        "off",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    ("delta", wire::Schema::Num),
    ("medianDelta", wire::Schema::Num),
    ("share", wire::Schema::OptJs(&wire::Schema::Num)),
    ("overlapping", wire::Schema::Bool),
    ("stated", wire::Schema::Str16),
]);

/// `difference` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__differenceWire")]
pub fn difference_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let label: String = r.string16()?;
        let unit: String = r.string16()?;
        let on_values: Vec<f64> = r.list(|r| r.f64())?;
        let off_values: Vec<f64> = r.list(|r| r.f64())?;
        let out = &port::difference(label, unit, on_values, off_values)?;
        wire::write_value(w, out, &S_DIFFERENCE_OUT)?;
        Ok(())
    })
}

static S_COMPARE_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("key", wire::Schema::Str16),
    ("arm", wire::Schema::Str16),
    ("runs", wire::Schema::Num),
    ("agentRuns", wire::Schema::Num),
    ("calls", wire::Schema::Map16(&wire::Schema::Num)),
    ("answerableSearches", wire::Schema::Num),
    ("indexTools", wire::Schema::Dyn),
    ("interceptions", wire::Schema::Num),
    ("interceptionsTakenUp", wire::Schema::Num),
    ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
    (
        "callsBeforeFirstEdit",
        wire::Schema::Map16(&wire::Schema::Num),
    ),
    ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "workingMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "elapsedMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "spendBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("atLeast", wire::Schema::Dyn),
            ("atMost", wire::Schema::Dyn),
            ("exact", wire::Schema::Bool),
        ])),
    ),
    (
        "total",
        wire::Schema::Obj(&[
            ("tokensIn", wire::Schema::Num),
            ("tokensOut", wire::Schema::Num),
            ("costCents", wire::Schema::Num),
        ]),
    ),
    (
        "index",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("status", wire::Schema::Str16),
            (
                "lastIndexDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncChangedFiles",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            ("indexSizeBytes", wire::Schema::OptJs(&wire::Schema::Num)),
        ])),
    ),
]));
static S_COMPARE_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "on",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Str16),
            ("arm", wire::Schema::Str16),
            ("runs", wire::Schema::Num),
            ("agentRuns", wire::Schema::Num),
            ("calls", wire::Schema::Map16(&wire::Schema::Dyn)),
            ("answerableSearches", wire::Schema::Num),
            ("indexTools", wire::Schema::Dyn),
            ("interceptions", wire::Schema::Num),
            ("interceptionsTakenUp", wire::Schema::Num),
            ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
            (
                "callsBeforeFirstEdit",
                wire::Schema::Map16(&wire::Schema::Dyn),
            ),
            ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
            (
                "workingMsBeforeFirstEdit",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "elapsedMsBeforeFirstEdit",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            ("spendBeforeFirstEdit", wire::Schema::Dyn),
            (
                "total",
                wire::Schema::Obj(&[
                    ("tokensIn", wire::Schema::Dyn),
                    ("tokensOut", wire::Schema::Dyn),
                    ("costCents", wire::Schema::Dyn),
                ]),
            ),
            ("index", wire::Schema::Dyn),
        ])),
    ),
    (
        "off",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("key", wire::Schema::Str16),
            ("arm", wire::Schema::Str16),
            ("runs", wire::Schema::Num),
            ("agentRuns", wire::Schema::Num),
            ("calls", wire::Schema::Map16(&wire::Schema::Dyn)),
            ("answerableSearches", wire::Schema::Num),
            ("indexTools", wire::Schema::Dyn),
            ("interceptions", wire::Schema::Num),
            ("interceptionsTakenUp", wire::Schema::Num),
            ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
            (
                "callsBeforeFirstEdit",
                wire::Schema::Map16(&wire::Schema::Dyn),
            ),
            ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
            (
                "workingMsBeforeFirstEdit",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "elapsedMsBeforeFirstEdit",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            ("spendBeforeFirstEdit", wire::Schema::Dyn),
            (
                "total",
                wire::Schema::Obj(&[
                    ("tokensIn", wire::Schema::Dyn),
                    ("tokensOut", wire::Schema::Dyn),
                    ("costCents", wire::Schema::Dyn),
                ]),
            ),
            ("index", wire::Schema::Dyn),
        ])),
    ),
    (
        "differences",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("label", wire::Schema::Str16),
            ("unit", wire::Schema::Str16),
            (
                "on",
                wire::Schema::Obj(&[
                    ("n", wire::Schema::Dyn),
                    ("total", wire::Schema::Dyn),
                    ("mean", wire::Schema::Dyn),
                    ("median", wire::Schema::Dyn),
                    ("min", wire::Schema::Dyn),
                    ("max", wire::Schema::Dyn),
                ]),
            ),
            (
                "off",
                wire::Schema::Obj(&[
                    ("n", wire::Schema::Dyn),
                    ("total", wire::Schema::Dyn),
                    ("mean", wire::Schema::Dyn),
                    ("median", wire::Schema::Dyn),
                    ("min", wire::Schema::Dyn),
                    ("max", wire::Schema::Dyn),
                ]),
            ),
            ("delta", wire::Schema::Num),
            ("medianDelta", wire::Schema::Num),
            ("share", wire::Schema::OptJs(&wire::Schema::Num)),
            ("overlapping", wire::Schema::Bool),
            ("stated", wire::Schema::Str16),
        ])),
    ),
    (
        "compliance",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("interceptions", wire::Schema::Num),
            ("takenUp", wire::Schema::Num),
            ("share", wire::Schema::Num),
        ])),
    ),
]);

/// `compare` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__compareWire")]
pub fn compare_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let items: Vec<Value> = r.list(|r| wire::read_value(r, S_COMPARE_0.inner()))?;
        let out = &port::compare(items)?;
        wire::write_value(w, out, &S_COMPARE_OUT)?;
        Ok(())
    })
}

static S_INDEX_COST_OF_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("key", wire::Schema::Str16),
    ("arm", wire::Schema::Str16),
    ("runs", wire::Schema::Num),
    ("agentRuns", wire::Schema::Num),
    ("calls", wire::Schema::Map16(&wire::Schema::Num)),
    ("answerableSearches", wire::Schema::Num),
    ("indexTools", wire::Schema::Dyn),
    ("interceptions", wire::Schema::Num),
    ("interceptionsTakenUp", wire::Schema::Num),
    ("takenUpAfter", wire::Schema::List(&wire::Schema::Num)),
    (
        "callsBeforeFirstEdit",
        wire::Schema::Map16(&wire::Schema::Num),
    ),
    ("firstEditAt", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "workingMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "elapsedMsBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "spendBeforeFirstEdit",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("atLeast", wire::Schema::Dyn),
            ("atMost", wire::Schema::Dyn),
            ("exact", wire::Schema::Bool),
        ])),
    ),
    (
        "total",
        wire::Schema::Obj(&[
            ("tokensIn", wire::Schema::Num),
            ("tokensOut", wire::Schema::Num),
            ("costCents", wire::Schema::Num),
        ]),
    ),
    (
        "index",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("status", wire::Schema::Str16),
            (
                "lastIndexDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncDurationMs",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            (
                "lastSyncChangedFiles",
                wire::Schema::OptJs(&wire::Schema::Num),
            ),
            ("indexSizeBytes", wire::Schema::OptJs(&wire::Schema::Num)),
        ])),
    ),
]));
static S_INDEX_COST_OF_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "builds",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    (
        "syncs",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    (
        "changedFiles",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    (
        "sizeBytes",
        wire::Schema::Obj(&[
            ("n", wire::Schema::Num),
            ("total", wire::Schema::Num),
            ("mean", wire::Schema::Num),
            ("median", wire::Schema::Num),
            ("min", wire::Schema::Num),
            ("max", wire::Schema::Num),
        ]),
    ),
    ("unrecorded", wire::Schema::Num),
]);

/// `indexCostOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__indexCostOfWire")]
pub fn index_cost_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let items: Vec<Value> = r.list(|r| wire::read_value(r, S_INDEX_COST_OF_0.inner()))?;
        let out = &port::index_cost_of(items)?;
        wire::write_value(w, out, &S_INDEX_COST_OF_OUT)?;
        Ok(())
    })
}

static S_SAYABLE_OUT: wire::Schema = wire::Schema::Str16;

/// `sayable` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__sayableWire")]
pub fn sayable_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let reason: String = r.string16()?;
        let fallback: String = r.string16()?;
        let out = &port::sayable(reason, fallback)?;
        wire::write_value(w, out, &S_SAYABLE_OUT)?;
        Ok(())
    })
}

static S_CAN_TRANSITION_INDEX_0: wire::Schema = wire::Schema::Dyn;
static S_CAN_TRANSITION_INDEX_1: wire::Schema = wire::Schema::Dyn;

/// `canTransitionIndex` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__canTransitionIndexWire")]
pub fn can_transition_index_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let from: Value = wire::read_value(r, &S_CAN_TRANSITION_INDEX_0)?;
        let to: Value = wire::read_value(r, &S_CAN_TRANSITION_INDEX_1)?;
        let out = &port::can_transition_index(from, to)?;
        w.bool(*out);
        Ok(())
    })
}

static S_REFUSE_INDEX_TRANSITION_0: wire::Schema = wire::Schema::Dyn;
static S_REFUSE_INDEX_TRANSITION_1: wire::Schema = wire::Schema::Dyn;

/// `refuseIndexTransition` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_rs__refuseIndexTransitionWire")]
pub fn refuse_index_transition_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let from: Value = wire::read_value(r, &S_REFUSE_INDEX_TRANSITION_0)?;
        let to: Value = wire::read_value(r, &S_REFUSE_INDEX_TRANSITION_1)?;
        let out = &port::refuse_index_transition(from, to)?;
        w.string16(out);
        Ok(())
    })
}
