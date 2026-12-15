//! `packages/core/src/memory.ts`: the bindings of rust/core-memory-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-memory-rs/src/port.rs"]
pub mod port;
#[path = "core_memory_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `containerScopeName`.
fn container_scope_name_inner(item: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let out = port::container_scope_name(item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_memory_rs__containerScopeName")]
pub fn container_scope_name(item: String) -> Result<String, JsError> {
    container_scope_name_inner(item).map_err(|e| JsError::new(&e))
}

/// `checkMemoryNote`.
fn check_memory_note_inner(note: String, scopes: String) -> Result<String, String> {
    let note = crate::js::from_json(&note)?;
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::check_memory_note(note, scopes)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_memory_rs__checkMemoryNote")]
pub fn check_memory_note(note: String, scopes: String) -> Result<String, JsError> {
    check_memory_note_inner(note, scopes).map_err(|e| JsError::new(&e))
}

/// `hasSkillSection`.
fn has_skill_section_inner(body: String, section: String) -> Result<bool, String> {
    let out = port::has_skill_section(body, section)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_memory_rs__hasSkillSection")]
pub fn has_skill_section(body: String, section: String) -> Result<bool, JsError> {
    has_skill_section_inner(body, section).map_err(|e| JsError::new(&e))
}

/// `skillProposalFingerprint`.
fn skill_proposal_fingerprint_inner(proposal: String) -> Result<String, String> {
    let proposal = crate::js::from_json(&proposal)?;
    let out = port::skill_proposal_fingerprint(proposal)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_memory_rs__skillProposalFingerprint")]
pub fn skill_proposal_fingerprint(proposal: String) -> Result<String, JsError> {
    skill_proposal_fingerprint_inner(proposal).map_err(|e| JsError::new(&e))
}

/// `summariseConsolidation`.
fn summarise_consolidation_inner(view: String) -> Result<String, String> {
    let view = crate::js::from_json(&view)?;
    let out = port::summarise_consolidation(view)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_memory_rs__summariseConsolidation")]
pub fn summarise_consolidation(view: String) -> Result<String, JsError> {
    summarise_consolidation_inner(view).map_err(|e| JsError::new(&e))
}

/// `memoryEntryState`.
fn memory_entry_state_inner(entry: String) -> Result<String, String> {
    let entry = crate::js::from_json(&entry)?;
    let out = port::memory_entry_state(entry)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_memory_rs__memoryEntryState")]
pub fn memory_entry_state(entry: String) -> Result<String, JsError> {
    memory_entry_state_inner(entry).map_err(|e| JsError::new(&e))
}

/// `memorySearchWords`.
fn memory_search_words_inner(query: String) -> Result<Vec<String>, String> {
    let out = port::memory_search_words(query)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_memory_rs__memorySearchWords")]
pub fn memory_search_words(query: String) -> Result<Vec<String>, JsError> {
    memory_search_words_inner(query).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_memory_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_memory_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_memory_rs__rustAnythingWireOut")]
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

static S_CONTAINER_SCOPE_NAME_0: wire::Schema = wire::Schema::Dyn;

/// `containerScopeName` over the binary wire.
#[wasm_bindgen(js_name = "core_memory_rs__containerScopeNameWire")]
pub fn container_scope_name_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_CONTAINER_SCOPE_NAME_0)?;
        let out = &port::container_scope_name(item)?;
        w.string16(out);
        Ok(())
    })
}

static S_CHECK_MEMORY_NOTE_0: wire::Schema = wire::Schema::Dyn;
static S_CHECK_MEMORY_NOTE_1: wire::Schema = wire::Schema::Dyn;
static S_CHECK_MEMORY_NOTE_OUT: wire::Schema = wire::Schema::Dyn;

/// `checkMemoryNote` over the binary wire.
#[wasm_bindgen(js_name = "core_memory_rs__checkMemoryNoteWire")]
pub fn check_memory_note_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let note: Value = wire::read_value(r, &S_CHECK_MEMORY_NOTE_0)?;
        let scopes: Value = wire::read_value(r, &S_CHECK_MEMORY_NOTE_1)?;
        let out = &port::check_memory_note(note, scopes)?;
        wire::write_value(w, out, &S_CHECK_MEMORY_NOTE_OUT)?;
        Ok(())
    })
}

static S_SKILL_PROPOSAL_FINGERPRINT_0: wire::Schema = wire::Schema::Dyn;

/// `skillProposalFingerprint` over the binary wire.
#[wasm_bindgen(js_name = "core_memory_rs__skillProposalFingerprintWire")]
pub fn skill_proposal_fingerprint_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let proposal: Value = wire::read_value(r, &S_SKILL_PROPOSAL_FINGERPRINT_0)?;
        let out = &port::skill_proposal_fingerprint(proposal)?;
        w.string16(out);
        Ok(())
    })
}

static S_SUMMARISE_CONSOLIDATION_0: wire::Schema = wire::Schema::Dyn;
static S_SUMMARISE_CONSOLIDATION_OUT: wire::Schema = wire::Schema::Dyn;

/// `summariseConsolidation` over the binary wire.
#[wasm_bindgen(js_name = "core_memory_rs__summariseConsolidationWire")]
pub fn summarise_consolidation_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let view: Value = wire::read_value(r, &S_SUMMARISE_CONSOLIDATION_0)?;
        let out = &port::summarise_consolidation(view)?;
        wire::write_value(w, out, &S_SUMMARISE_CONSOLIDATION_OUT)?;
        Ok(())
    })
}

static S_MEMORY_ENTRY_STATE_0: wire::Schema = wire::Schema::Dyn;
static S_MEMORY_ENTRY_STATE_OUT: wire::Schema = wire::Schema::Dyn;

/// `memoryEntryState` over the binary wire.
#[wasm_bindgen(js_name = "core_memory_rs__memoryEntryStateWire")]
pub fn memory_entry_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entry: Value = wire::read_value(r, &S_MEMORY_ENTRY_STATE_0)?;
        let out = &port::memory_entry_state(entry)?;
        wire::write_value(w, out, &S_MEMORY_ENTRY_STATE_OUT)?;
        Ok(())
    })
}
