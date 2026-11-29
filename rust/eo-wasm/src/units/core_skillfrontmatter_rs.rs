//! `packages/core/src/skillFrontmatter.ts`: the bindings of rust/core-skillfrontmatter-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-skillfrontmatter-rs/src/port.rs"]
pub mod port;
#[path = "../../../core-skillfrontmatter-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `yamlQuoted`.
fn yaml_quoted_inner(value: String) -> Result<String, String> {
    let out = port::yaml_quoted(value)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__yamlQuoted")]
pub fn yaml_quoted(value: String) -> Result<String, JsError> {
    yaml_quoted_inner(value).map_err(|e| JsError::new(&e))
}

/// `yamlUnquoted`.
fn yaml_unquoted_inner(scalar: String) -> Result<String, String> {
    let out = port::yaml_unquoted(scalar)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__yamlUnquoted")]
pub fn yaml_unquoted(scalar: String) -> Result<String, JsError> {
    yaml_unquoted_inner(scalar).map_err(|e| JsError::new(&e))
}

/// `skillFrontmatter`.
fn skill_frontmatter_inner(skill: String) -> Result<String, String> {
    let skill = crate::js::from_json(&skill)?;
    let out = port::skill_frontmatter(skill)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__skillFrontmatter")]
pub fn skill_frontmatter(skill: String) -> Result<String, JsError> {
    skill_frontmatter_inner(skill).map_err(|e| JsError::new(&e))
}

/// `renderSkillMarkdown`.
fn render_skill_markdown_inner(skill: String) -> Result<String, String> {
    let skill = crate::js::from_json(&skill)?;
    let out = port::render_skill_markdown(skill)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__renderSkillMarkdown")]
pub fn render_skill_markdown(skill: String) -> Result<String, JsError> {
    render_skill_markdown_inner(skill).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__rustAnythingWireOut")]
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

static S_YAML_UNQUOTED_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `yamlUnquoted` over the binary wire.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__yamlUnquotedWire")]
pub fn yaml_unquoted_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scalar: String = r.string16()?;
        let out = &port::yaml_unquoted(scalar)?;
        wire::write_value(w, out, &S_YAML_UNQUOTED_OUT)?;
        Ok(())
    })
}

static S_SKILL_FRONTMATTER_0: wire::Schema = wire::Schema::Dyn;

/// `skillFrontmatter` over the binary wire.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__skillFrontmatterWire")]
pub fn skill_frontmatter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skill: Value = wire::read_value(r, &S_SKILL_FRONTMATTER_0)?;
        let out = &port::skill_frontmatter(skill)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILL_MARKDOWN_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkillMarkdown` over the binary wire.
#[wasm_bindgen(js_name = "core_skillfrontmatter_rs__renderSkillMarkdownWire")]
pub fn render_skill_markdown_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skill: Value = wire::read_value(r, &S_RENDER_SKILL_MARKDOWN_0)?;
        let out = &port::render_skill_markdown(skill)?;
        w.string16(out);
        Ok(())
    })
}
