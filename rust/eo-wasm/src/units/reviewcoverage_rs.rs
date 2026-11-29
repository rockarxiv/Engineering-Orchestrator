//! `packages/engine/src/reviewCoverage.ts`: the bindings of rust/reviewcoverage-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../reviewcoverage-rs/src/port.rs"]
pub mod port;
#[path = "../../../reviewcoverage-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `summariseCriteriaCoverage`.
fn summarise_criteria_coverage_inner(
    criteria: Vec<String>,
    coverage: String,
) -> Result<String, String> {
    let coverage = crate::js::from_json(&coverage)?;
    let out = port::summarise_criteria_coverage(criteria, coverage)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "reviewcoverage_rs__summariseCriteriaCoverage")]
pub fn summarise_criteria_coverage(
    criteria: Vec<String>,
    coverage: String,
) -> Result<String, JsError> {
    summarise_criteria_coverage_inner(criteria, coverage).map_err(|e| JsError::new(&e))
}

/// `reviewCensus`.
fn review_census_inner(by_item: String) -> Result<String, String> {
    let by_item = crate::js::from_json(&by_item)?;
    let out = port::review_census(by_item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "reviewcoverage_rs__reviewCensus")]
pub fn review_census(by_item: String) -> Result<String, JsError> {
    review_census_inner(by_item).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "reviewcoverage_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "reviewcoverage_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "reviewcoverage_rs__rustAnythingWireOut")]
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

static S_SUMMARISE_CRITERIA_COVERAGE_1: wire::Schema = wire::Schema::Dyn;
static S_SUMMARISE_CRITERIA_COVERAGE_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "entries",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("criterion", wire::Schema::Str16),
            ("state", wire::Schema::Str16),
            ("note", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    (
        "extra",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("criterion", wire::Schema::Str16),
            ("state", wire::Schema::Str16),
            ("note", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    ("declared", wire::Schema::Num),
    ("met", wire::Schema::Num),
    ("notMet", wire::Schema::Num),
    ("notAssessed", wire::Schema::Num),
    ("notReported", wire::Schema::Num),
    ("unexamined", wire::Schema::Num),
    ("complete", wire::Schema::Bool),
]);

/// `summariseCriteriaCoverage` over the binary wire.
#[wasm_bindgen(js_name = "reviewcoverage_rs__summariseCriteriaCoverageWire")]
pub fn summarise_criteria_coverage_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let criteria: Vec<String> = r.list(|r| r.string16())?;
        let coverage: Value = wire::read_value(r, &S_SUMMARISE_CRITERIA_COVERAGE_1)?;
        let out = &port::summarise_criteria_coverage(criteria, coverage)?;
        wire::write_value(w, out, &S_SUMMARISE_CRITERIA_COVERAGE_OUT)?;
        Ok(())
    })
}

static S_REVIEW_CENSUS_0: wire::Schema = wire::Schema::Dyn;
static S_REVIEW_CENSUS_OUT: wire::Schema = wire::Schema::Obj(&[
    ("items", wire::Schema::Num),
    ("reviews", wire::Schema::Num),
    ("approvals", wire::Schema::Num),
    ("rejections", wire::Schema::Num),
    ("needsInput", wire::Schema::Num),
    ("singleIssue", wire::Schema::Num),
    ("singleIssueShare", wire::Schema::OptJs(&wire::Schema::Num)),
    (
        "issuesPerRejection",
        wire::Schema::OptJs(&wire::Schema::Num),
    ),
    (
        "issueHistogram",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("issues", wire::Schema::Num),
            ("rejections", wire::Schema::Num),
        ])),
    ),
    ("roundsPerItem", wire::Schema::OptJs(&wire::Schema::Num)),
    ("maxRounds", wire::Schema::Num),
    ("rejectionsWithCriteria", wire::Schema::Num),
    ("fullCoverage", wire::Schema::Num),
    ("fullCoverageShare", wire::Schema::OptJs(&wire::Schema::Num)),
]);

/// `reviewCensus` over the binary wire.
#[wasm_bindgen(js_name = "reviewcoverage_rs__reviewCensusWire")]
pub fn review_census_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let by_item: Value = wire::read_value(r, &S_REVIEW_CENSUS_0)?;
        let out = &port::review_census(by_item)?;
        wire::write_value(w, out, &S_REVIEW_CENSUS_OUT)?;
        Ok(())
    })
}
