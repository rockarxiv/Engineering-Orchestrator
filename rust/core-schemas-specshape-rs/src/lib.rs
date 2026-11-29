//! JS bindings for `packages/core/src/schemas/specShape.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `fieldLabel`.
fn field_label_inner(name: String) -> Result<String, String> {
    let out = port::field_label(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "fieldLabel")]
pub fn field_label(name: String) -> Result<String, JsError> {
    field_label_inner(name).map_err(|e| JsError::new(&e))
}

/// `specFields`.
fn spec_fields_inner(shape: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let out = port::spec_fields(shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "specFields")]
pub fn spec_fields(shape: String) -> Result<String, JsError> {
    spec_fields_inner(shape).map_err(|e| JsError::new(&e))
}

/// `criteriaField`.
fn criteria_field_inner(shape: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let out = port::criteria_field(shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "criteriaField")]
pub fn criteria_field(shape: String) -> Result<String, JsError> {
    criteria_field_inner(shape).map_err(|e| JsError::new(&e))
}

/// `criteriaOfferField`.
fn criteria_offer_field_inner(shape: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let out = port::criteria_offer_field(shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "criteriaOfferField")]
pub fn criteria_offer_field(shape: String) -> Result<String, JsError> {
    criteria_offer_field_inner(shape).map_err(|e| JsError::new(&e))
}

/// `withoutEoKeywords`.
fn without_eo_keywords_inner(property: String) -> Result<String, String> {
    let property = crate::js::from_json(&property)?;
    let out = port::without_eo_keywords(property)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "withoutEoKeywords")]
pub fn without_eo_keywords(property: String) -> Result<String, JsError> {
    without_eo_keywords_inner(property).map_err(|e| JsError::new(&e))
}

/// `specIssues`.
fn spec_issues_inner(shape: String, spec: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let spec = crate::js::from_json(&spec)?;
    let out = port::spec_issues(shape, spec)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "specIssues")]
pub fn spec_issues(shape: String, spec: String) -> Result<String, JsError> {
    spec_issues_inner(shape, spec).map_err(|e| JsError::new(&e))
}

/// `typeOwnedSpec`.
fn type_owned_spec_inner(shape: String, spec: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let spec = crate::js::from_json(&spec)?;
    let out = port::type_owned_spec(shape, spec)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "typeOwnedSpec")]
pub fn type_owned_spec(shape: String, spec: String) -> Result<String, JsError> {
    type_owned_spec_inner(shape, spec).map_err(|e| JsError::new(&e))
}

/// `withShapeDefaults`.
fn with_shape_defaults_inner(shape: String, spec: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let spec = crate::js::from_json(&spec)?;
    let out = port::with_shape_defaults(shape, spec)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "withShapeDefaults")]
pub fn with_shape_defaults(shape: String, spec: String) -> Result<String, JsError> {
    with_shape_defaults_inner(shape, spec).map_err(|e| JsError::new(&e))
}

/// `missingSpecFields`.
fn missing_spec_fields_inner(shape: String, spec: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let spec = crate::js::from_json(&spec)?;
    let out = port::missing_spec_fields(shape, spec)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "missingSpecFields")]
pub fn missing_spec_fields(shape: String, spec: String) -> Result<String, JsError> {
    missing_spec_fields_inner(shape, spec).map_err(|e| JsError::new(&e))
}

/// `narrowEnvelopeField`.
fn narrow_envelope_field_inner(envelope: String, declared: String) -> Result<String, String> {
    let envelope = crate::js::from_json(&envelope)?;
    let declared = crate::js::from_json(&declared)?;
    let out = port::narrow_envelope_field(envelope, declared)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "narrowEnvelopeField")]
pub fn narrow_envelope_field(envelope: String, declared: String) -> Result<String, JsError> {
    narrow_envelope_field_inner(envelope, declared).map_err(|e| JsError::new(&e))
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

static S_SPEC_FIELDS_0: wire::Schema = wire::Schema::Dyn;
static S_SPEC_FIELDS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("phrase", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    (
        "values",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("criteria", wire::Schema::Bool),
    ("offer", wire::Schema::Bool),
    ("added", wire::Schema::Bool),
]));

/// `specFields` over the binary wire.
#[wasm_bindgen(js_name = "specFieldsWire")]
pub fn spec_fields_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_SPEC_FIELDS_0)?;
        let out = &port::spec_fields(shape)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_SPEC_FIELDS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_CRITERIA_FIELD_0: wire::Schema = wire::Schema::Dyn;
static S_CRITERIA_FIELD_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("phrase", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    (
        "values",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("criteria", wire::Schema::Bool),
    ("offer", wire::Schema::Bool),
    ("added", wire::Schema::Bool),
]));

/// `criteriaField` over the binary wire.
#[wasm_bindgen(js_name = "criteriaFieldWire")]
pub fn criteria_field_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_CRITERIA_FIELD_0)?;
        let out = &port::criteria_field(shape)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_CRITERIA_FIELD_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_CRITERIA_OFFER_FIELD_0: wire::Schema = wire::Schema::Dyn;
static S_CRITERIA_OFFER_FIELD_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("phrase", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    (
        "values",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("criteria", wire::Schema::Bool),
    ("offer", wire::Schema::Bool),
    ("added", wire::Schema::Bool),
]));

/// `criteriaOfferField` over the binary wire.
#[wasm_bindgen(js_name = "criteriaOfferFieldWire")]
pub fn criteria_offer_field_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_CRITERIA_OFFER_FIELD_0)?;
        let out = &port::criteria_offer_field(shape)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_CRITERIA_OFFER_FIELD_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_WITHOUT_EO_KEYWORDS_0: wire::Schema = wire::Schema::Dyn;
static S_WITHOUT_EO_KEYWORDS_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `withoutEoKeywords` over the binary wire.
#[wasm_bindgen(js_name = "withoutEoKeywordsWire")]
pub fn without_eo_keywords_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let property: serde_json::Value = wire::read_value(r, &S_WITHOUT_EO_KEYWORDS_0)?;
        let out = &port::without_eo_keywords(property)?;
        wire::write_value(w, out, &S_WITHOUT_EO_KEYWORDS_OUT)?;
        Ok(())
    })
}

static S_SPEC_ISSUES_0: wire::Schema = wire::Schema::Dyn;
static S_SPEC_ISSUES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("path", wire::Schema::List(&wire::Schema::Dyn)),
    ("message", wire::Schema::Str16),
]));

/// `specIssues` over the binary wire.
#[wasm_bindgen(js_name = "specIssuesWire")]
pub fn spec_issues_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_SPEC_ISSUES_0)?;
        let spec: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::spec_issues(shape, spec)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_SPEC_ISSUES_OUT.inner())?;
        }
        Ok(())
    })
}

static S_TYPE_OWNED_SPEC_0: wire::Schema = wire::Schema::Dyn;
static S_TYPE_OWNED_SPEC_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `typeOwnedSpec` over the binary wire.
#[wasm_bindgen(js_name = "typeOwnedSpecWire")]
pub fn type_owned_spec_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_TYPE_OWNED_SPEC_0)?;
        let spec: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::type_owned_spec(shape, spec)?;
        wire::write_value(w, out, &S_TYPE_OWNED_SPEC_OUT)?;
        Ok(())
    })
}

static S_WITH_SHAPE_DEFAULTS_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_SHAPE_DEFAULTS_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_SHAPE_DEFAULTS_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `withShapeDefaults` over the binary wire.
#[wasm_bindgen(js_name = "withShapeDefaultsWire")]
pub fn with_shape_defaults_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_WITH_SHAPE_DEFAULTS_0)?;
        let spec: serde_json::Value = wire::read_value(r, &S_WITH_SHAPE_DEFAULTS_1)?;
        let out = &port::with_shape_defaults(shape, spec)?;
        wire::write_value(w, out, &S_WITH_SHAPE_DEFAULTS_OUT)?;
        Ok(())
    })
}

static S_MISSING_SPEC_FIELDS_0: wire::Schema = wire::Schema::Dyn;
static S_MISSING_SPEC_FIELDS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("phrase", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("required", wire::Schema::Bool),
    (
        "values",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("criteria", wire::Schema::Bool),
    ("offer", wire::Schema::Bool),
    ("added", wire::Schema::Bool),
]));

/// `missingSpecFields` over the binary wire.
#[wasm_bindgen(js_name = "missingSpecFieldsWire")]
pub fn missing_spec_fields_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: serde_json::Value = wire::read_value(r, &S_MISSING_SPEC_FIELDS_0)?;
        let spec: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::missing_spec_fields(shape, spec)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_MISSING_SPEC_FIELDS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_NARROW_ENVELOPE_FIELD_0: wire::Schema = wire::Schema::Dyn;
static S_NARROW_ENVELOPE_FIELD_1: wire::Schema = wire::Schema::Dyn;
static S_NARROW_ENVELOPE_FIELD_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `narrowEnvelopeField` over the binary wire.
#[wasm_bindgen(js_name = "narrowEnvelopeFieldWire")]
pub fn narrow_envelope_field_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let envelope: serde_json::Value = wire::read_value(r, &S_NARROW_ENVELOPE_FIELD_0)?;
        let declared: serde_json::Value = wire::read_value(r, &S_NARROW_ENVELOPE_FIELD_1)?;
        let out = &port::narrow_envelope_field(envelope, declared)?;
        wire::write_value(w, out, &S_NARROW_ENVELOPE_FIELD_OUT)?;
        Ok(())
    })
}
