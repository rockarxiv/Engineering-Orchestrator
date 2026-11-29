//! JS bindings for `apps/desktop/src/main/agentAttachments/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `cliToolsPromptSection`.
fn cli_tools_prompt_section_inner(tools: String) -> Result<String, String> {
    let tools = crate::js::from_json(&tools)?;
    let out = port::cli_tools_prompt_section(tools)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "cliToolsPromptSection")]
pub fn cli_tools_prompt_section(tools: String) -> Result<String, JsError> {
    cli_tools_prompt_section_inner(tools).map_err(|e| JsError::new(&e))
}

/// `openingPrompt`.
fn opening_prompt_inner(
    context: String,
    skills_section: String,
    cli_tools: String,
) -> Result<String, String> {
    let cli_tools = crate::js::from_json(&cli_tools)?;
    let out = port::opening_prompt(context, skills_section, cli_tools)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "openingPrompt")]
pub fn opening_prompt(
    context: String,
    skills_section: String,
    cli_tools: String,
) -> Result<String, JsError> {
    opening_prompt_inner(context, skills_section, cli_tools).map_err(|e| JsError::new(&e))
}

/// `missingCliToolNotice`.
fn missing_cli_tool_notice_inner(tool: String, agent_name: String) -> Result<String, String> {
    let tool = crate::js::from_json(&tool)?;
    let out = port::missing_cli_tool_notice(tool, agent_name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "missingCliToolNotice")]
pub fn missing_cli_tool_notice(tool: String, agent_name: String) -> Result<String, JsError> {
    missing_cli_tool_notice_inner(tool, agent_name).map_err(|e| JsError::new(&e))
}

/// `oneLine`.
fn one_line_inner(text: String) -> Result<String, String> {
    let out = port::one_line(text)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "oneLine")]
pub fn one_line(text: String) -> Result<String, JsError> {
    one_line_inner(text).map_err(|e| JsError::new(&e))
}

/// `skillsPromptSection`.
fn skills_prompt_section_inner(offered: String, how_to_open: String) -> Result<String, String> {
    let offered = crate::js::from_json(&offered)?;
    let out = port::skills_prompt_section(offered, how_to_open)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "skillsPromptSection")]
pub fn skills_prompt_section(offered: String, how_to_open: String) -> Result<String, JsError> {
    skills_prompt_section_inner(offered, how_to_open).map_err(|e| JsError::new(&e))
}

/// `withSkillsSection`.
fn with_skills_section_inner(context: String, section: String) -> Result<String, String> {
    let out = port::with_skills_section(context, section)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "withSkillsSection")]
pub fn with_skills_section(context: String, section: String) -> Result<String, JsError> {
    with_skills_section_inner(context, section).map_err(|e| JsError::new(&e))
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

static S_CLI_TOOLS_PROMPT_SECTION_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("command", wire::Schema::Str16),
    ("description", wire::Schema::Str16),
    ("path", wire::Schema::Str16),
]));

/// `cliToolsPromptSection` over the binary wire.
#[wasm_bindgen(js_name = "cliToolsPromptSectionWire")]
pub fn cli_tools_prompt_section_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let tools: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_CLI_TOOLS_PROMPT_SECTION_0.inner()))?;
        let out = &port::cli_tools_prompt_section(tools)?;
        w.string16(out);
        Ok(())
    })
}

static S_OPENING_PROMPT_2: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
        ("command", wire::Schema::Str16),
        ("description", wire::Schema::Str16),
        ("path", wire::Schema::Str16),
    ])));

/// `openingPrompt` over the binary wire.
#[wasm_bindgen(js_name = "openingPromptWire")]
pub fn opening_prompt_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let context: String = r.string16()?;
        let skills_section: String = r.string16()?;
        let cli_tools: Option<Vec<serde_json::Value>> =
            r.opt_js(|r| r.list(|r| wire::read_value(r, S_OPENING_PROMPT_2.inner().inner())))?;
        let out = &port::opening_prompt(context, skills_section, cli_tools)?;
        w.string16(out);
        Ok(())
    })
}

static S_MISSING_CLI_TOOL_NOTICE_0: wire::Schema = wire::Schema::Dyn;

/// `missingCliToolNotice` over the binary wire.
#[wasm_bindgen(js_name = "missingCliToolNoticeWire")]
pub fn missing_cli_tool_notice_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let tool: serde_json::Value = wire::read_value(r, &S_MISSING_CLI_TOOL_NOTICE_0)?;
        let agent_name: String = r.string16()?;
        let out = &port::missing_cli_tool_notice(tool, agent_name)?;
        w.string16(out);
        Ok(())
    })
}

static S_SKILLS_PROMPT_SECTION_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("description", wire::Schema::Str16),
]));

/// `skillsPromptSection` over the binary wire.
#[wasm_bindgen(js_name = "skillsPromptSectionWire")]
pub fn skills_prompt_section_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let offered: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_SKILLS_PROMPT_SECTION_0.inner()))?;
        let how_to_open: String = r.string16()?;
        let out = &port::skills_prompt_section(offered, how_to_open)?;
        w.string16(out);
        Ok(())
    })
}
