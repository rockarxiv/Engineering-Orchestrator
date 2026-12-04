//! `apps/desktop/src/main/gallery/`: the bindings of rust/desktop-gallery-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-gallery-rs/src/port.rs"]
pub mod port;
#[path = "desktop_gallery_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `firstItemBrief`.
fn first_item_brief_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::first_item_brief(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__firstItemBrief")]
pub fn first_item_brief(input: String) -> Result<String, JsError> {
    first_item_brief_inner(input).map_err(|e| JsError::new(&e))
}

/// `openingQuestionOf`.
fn opening_question_of_inner(template: String) -> Result<String, String> {
    let template = crate::js::from_json(&template)?;
    let out = port::opening_question_of(template)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__openingQuestionOf")]
pub fn opening_question_of(template: String) -> Result<String, JsError> {
    opening_question_of_inner(template).map_err(|e| JsError::new(&e))
}

/// `galleryBlanks`.
fn gallery_blanks_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::gallery_blanks(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryBlanks")]
pub fn gallery_blanks(document: String) -> Result<String, JsError> {
    gallery_blanks_inner(document).map_err(|e| JsError::new(&e))
}

/// `repositoryAnswer`.
fn repository_answer_inner(document: String, answers: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let answers = crate::js::from_json(&answers)?;
    let out = port::repository_answer(document, answers)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__repositoryAnswer")]
pub fn repository_answer(document: String, answers: String) -> Result<String, JsError> {
    repository_answer_inner(document, answers).map_err(|e| JsError::new(&e))
}

/// `wantsRepository`.
fn wants_repository_inner(document: String) -> Result<bool, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::wants_repository(document)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__wantsRepository")]
pub fn wants_repository(document: String) -> Result<bool, JsError> {
    wants_repository_inner(document).map_err(|e| JsError::new(&e))
}

/// `gallerySteps`.
fn gallery_steps_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::gallery_steps(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__gallerySteps")]
pub fn gallery_steps(document: String) -> Result<String, JsError> {
    gallery_steps_inner(document).map_err(|e| JsError::new(&e))
}

/// `galleryRoleSlots`.
fn gallery_role_slots_inner(document: String) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let out = port::gallery_role_slots(document)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryRoleSlots")]
pub fn gallery_role_slots(document: String) -> Result<String, JsError> {
    gallery_role_slots_inner(document).map_err(|e| JsError::new(&e))
}

/// `galleryNeeds`.
fn gallery_needs_inner(
    preflight: String,
    extra: String,
    signed_in: String,
) -> Result<String, String> {
    let preflight = crate::js::from_json(&preflight)?;
    let extra = crate::js::from_json(&extra)?;
    let signed_in = crate::js::from_json(&signed_in)?;
    let out = port::gallery_needs(preflight, extra, signed_in)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryNeeds")]
pub fn gallery_needs(
    preflight: String,
    extra: String,
    signed_in: String,
) -> Result<String, JsError> {
    gallery_needs_inner(preflight, extra, signed_in).map_err(|e| JsError::new(&e))
}

/// `stepInputValues`.
fn step_input_values_inner(
    document: String,
    blanks: String,
    answers: String,
) -> Result<String, String> {
    let document = crate::js::from_json(&document)?;
    let blanks = crate::js::from_json(&blanks)?;
    let answers = crate::js::from_json(&answers)?;
    let out = port::step_input_values(document, blanks, answers)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__stepInputValues")]
pub fn step_input_values(
    document: String,
    blanks: String,
    answers: String,
) -> Result<String, JsError> {
    step_input_values_inner(document, blanks, answers).map_err(|e| JsError::new(&e))
}

/// `runtimeName`.
fn runtime_name_inner(id: String) -> Result<String, String> {
    let out = port::runtime_name(id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_gallery_rs__runtimeName")]
pub fn runtime_name(id: String) -> Result<String, JsError> {
    runtime_name_inner(id).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_gallery_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_gallery_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_gallery_rs__rustAnythingWireOut")]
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

static S_FIRST_ITEM_BRIEF_0: wire::Schema = wire::Schema::Dyn;

/// `firstItemBrief` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__firstItemBriefWire")]
pub fn first_item_brief_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_FIRST_ITEM_BRIEF_0)?;
        let out = &port::first_item_brief(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_OPENING_QUESTION_OF_0: wire::Schema = wire::Schema::Dyn;

/// `openingQuestionOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__openingQuestionOfWire")]
pub fn opening_question_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let template: Value = wire::read_value(r, &S_OPENING_QUESTION_OF_0)?;
        let out = &port::opening_question_of(template)?;
        w.string16(out);
        Ok(())
    })
}

static S_GALLERY_BLANKS_0: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_BLANKS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("key", wire::Schema::Str16),
    ("kind", wire::Schema::Dyn),
    ("label", wire::Schema::Str16),
    ("help", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    ("default", wire::Schema::Str16),
    ("valueType", wire::Schema::Dyn),
    ("connector", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `galleryBlanks` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryBlanksWire")]
pub fn gallery_blanks_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_GALLERY_BLANKS_0)?;
        let out = &port::gallery_blanks(document)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_GALLERY_BLANKS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_REPOSITORY_ANSWER_0: wire::Schema = wire::Schema::Dyn;
static S_REPOSITORY_ANSWER_1: wire::Schema = wire::Schema::Dyn;

/// `repositoryAnswer` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__repositoryAnswerWire")]
pub fn repository_answer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_REPOSITORY_ANSWER_0)?;
        let answers: Value = wire::read_value(r, &S_REPOSITORY_ANSWER_1)?;
        let out = &port::repository_answer(document, answers)?;
        w.string16(out);
        Ok(())
    })
}

static S_WANTS_REPOSITORY_0: wire::Schema = wire::Schema::Dyn;

/// `wantsRepository` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__wantsRepositoryWire")]
pub fn wants_repository_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_WANTS_REPOSITORY_0)?;
        let out = &port::wants_repository(document)?;
        w.bool(*out);
        Ok(())
    })
}

static S_GALLERY_STEPS_0: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_STEPS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `gallerySteps` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryStepsWire")]
pub fn gallery_steps_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_GALLERY_STEPS_0)?;
        let out = &port::gallery_steps(document)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_GALLERY_STEPS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_GALLERY_ROLE_SLOTS_0: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_ROLE_SLOTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("stepId", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
]));

/// `galleryRoleSlots` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryRoleSlotsWire")]
pub fn gallery_role_slots_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_GALLERY_ROLE_SLOTS_0)?;
        let out = &port::gallery_role_slots(document)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_GALLERY_ROLE_SLOTS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_GALLERY_NEEDS_0: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_NEEDS_1: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_NEEDS_2: wire::Schema = wire::Schema::Dyn;
static S_GALLERY_NEEDS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `galleryNeeds` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__galleryNeedsWire")]
pub fn gallery_needs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let preflight: Value = wire::read_value(r, &S_GALLERY_NEEDS_0)?;
        let extra: Value = wire::read_value(r, &S_GALLERY_NEEDS_1)?;
        let signed_in: Value = wire::read_value(r, &S_GALLERY_NEEDS_2)?;
        let out = &port::gallery_needs(preflight, extra, signed_in)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_GALLERY_NEEDS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_STEP_INPUT_VALUES_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_INPUT_VALUES_1: wire::Schema = wire::Schema::Dyn;
static S_STEP_INPUT_VALUES_2: wire::Schema = wire::Schema::Dyn;

/// `stepInputValues` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__stepInputValuesWire")]
pub fn step_input_values_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let document: Value = wire::read_value(r, &S_STEP_INPUT_VALUES_0)?;
        let blanks: Value = wire::read_value(r, &S_STEP_INPUT_VALUES_1)?;
        let answers: Value = wire::read_value(r, &S_STEP_INPUT_VALUES_2)?;
        let out = &port::step_input_values(document, blanks, answers)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_RUNTIME_NAME_OUT: wire::Schema = wire::Schema::Str16;

/// `runtimeName` over the binary wire.
#[wasm_bindgen(js_name = "desktop_gallery_rs__runtimeNameWire")]
pub fn runtime_name_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let id: String = r.string16()?;
        let out = &port::runtime_name(id)?;
        wire::write_value(w, out, &S_RUNTIME_NAME_OUT)?;
        Ok(())
    })
}
