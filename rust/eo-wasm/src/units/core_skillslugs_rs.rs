//! `packages/core/src/skillSlugs.ts`: the bindings of rust/core-skillslugs-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-skillslugs-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-skillslugs-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `slugifySkillName`.
fn slugify_skill_name_inner(name: String) -> Result<String, String> {
    let out = port::slugify_skill_name(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_skillslugs_rs__slugifySkillName")]
pub fn slugify_skill_name(name: String) -> Result<String, JsError> {
    slugify_skill_name_inner(name).map_err(|e| JsError::new(&e))
}

/// `allocateSkillSlugs`.
fn allocate_skill_slugs_inner(requests: String, taken: String) -> Result<Vec<String>, String> {
    let requests = crate::js::from_json(&requests)?;
    let taken = crate::js::from_json(&taken)?;
    let out = port::allocate_skill_slugs(requests, taken)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_skillslugs_rs__allocateSkillSlugs")]
pub fn allocate_skill_slugs(requests: String, taken: String) -> Result<Vec<String>, JsError> {
    allocate_skill_slugs_inner(requests, taken).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_skillslugs_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_skillslugs_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_skillslugs_rs__rustAnythingWireOut")]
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

static S_ALLOCATE_SKILL_SLUGS_0: wire::Schema = wire::Schema::Dyn;

/// `allocateSkillSlugs` over the binary wire.
#[wasm_bindgen(js_name = "core_skillslugs_rs__allocateSkillSlugsWire")]
pub fn allocate_skill_slugs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let requests: Value = wire::read_value(r, &S_ALLOCATE_SKILL_SLUGS_0)?;
        let taken: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::allocate_skill_slugs(requests, taken)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}
