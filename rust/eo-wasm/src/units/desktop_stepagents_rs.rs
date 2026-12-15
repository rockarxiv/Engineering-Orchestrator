//! `apps/desktop/src/main/stepAgents.ts`: the bindings of rust/desktop-stepagents-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-stepagents-rs/src/port.rs"]
pub mod port;
#[path = "desktop_stepagents_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `agentForKind`.
fn agent_for_kind_inner(
    agents: String,
    kind: String,
    project_id: String,
    options: String,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let kind = crate::js::from_json(&kind)?;
    let project_id = crate::js::from_json(&project_id)?;
    let options = crate::js::from_json(&options)?;
    let out = port::agent_for_kind(agents, kind, project_id, options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentForKind")]
pub fn agent_for_kind(
    agents: String,
    kind: String,
    project_id: String,
    options: String,
) -> Result<String, JsError> {
    agent_for_kind_inner(agents, kind, project_id, options).map_err(|e| JsError::new(&e))
}

/// `kindCandidates`.
fn kind_candidates_inner(agents: String, kind: String, project: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let kind = crate::js::from_json(&kind)?;
    let project = crate::js::from_json(&project)?;
    let out = port::kind_candidates(agents, kind, project)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_stepagents_rs__kindCandidates")]
pub fn kind_candidates(agents: String, kind: String, project: String) -> Result<String, JsError> {
    kind_candidates_inner(agents, kind, project).map_err(|e| JsError::new(&e))
}

/// `agentNamedForKind`.
fn agent_named_for_kind_inner(
    agents: String,
    steps: String,
    kind: String,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let steps = crate::js::from_json(&steps)?;
    let kind = crate::js::from_json(&kind)?;
    let out = port::agent_named_for_kind(agents, steps, kind)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentNamedForKind")]
pub fn agent_named_for_kind(
    agents: String,
    steps: String,
    kind: String,
) -> Result<String, JsError> {
    agent_named_for_kind_inner(agents, steps, kind).map_err(|e| JsError::new(&e))
}

/// `withKind`.
fn with_kind_inner(agents: String, step: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let step = crate::js::from_json(&step)?;
    let out = port::with_kind(agents, step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_stepagents_rs__withKind")]
pub fn with_kind(agents: String, step: String) -> Result<String, JsError> {
    with_kind_inner(agents, step).map_err(|e| JsError::new(&e))
}

/// `agentNamed`.
fn agent_named_inner(agents: String, name: String, project_id: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let name = crate::js::from_json(&name)?;
    let project_id = crate::js::from_json(&project_id)?;
    let out = port::agent_named(agents, name, project_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentNamed")]
pub fn agent_named(agents: String, name: String, project_id: String) -> Result<String, JsError> {
    agent_named_inner(agents, name, project_id).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__rustAnythingWireOut")]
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

static S_AGENT_FOR_KIND_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_FOR_KIND_1: wire::Schema = wire::Schema::Dyn;
static S_AGENT_FOR_KIND_2: wire::Schema = wire::Schema::Dyn;
static S_AGENT_FOR_KIND_3: wire::Schema = wire::Schema::Dyn;
static S_AGENT_FOR_KIND_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
    ("role", wire::Schema::Str16),
    ("provider", wire::Schema::Str16),
    ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("instructions", wire::Schema::Str16),
    ("promptHash", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("config", wire::Schema::Map16(&wire::Schema::Dyn)),
    ("enabled", wire::Schema::Bool),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("deletedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("projectId", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `agentForKind` over the binary wire.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentForKindWire")]
pub fn agent_for_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_AGENT_FOR_KIND_0)?;
        let kind: Value = wire::read_value(r, &S_AGENT_FOR_KIND_1)?;
        let project_id: Value = wire::read_value(r, &S_AGENT_FOR_KIND_2)?;
        let options: Value = wire::read_value(r, &S_AGENT_FOR_KIND_3)?;
        let out = &port::agent_for_kind(agents, kind, project_id, options)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_AGENT_FOR_KIND_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_KIND_CANDIDATES_0: wire::Schema = wire::Schema::Dyn;
static S_KIND_CANDIDATES_1: wire::Schema = wire::Schema::Dyn;
static S_KIND_CANDIDATES_2: wire::Schema = wire::Schema::Dyn;
static S_KIND_CANDIDATES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
    ("role", wire::Schema::Str16),
    ("provider", wire::Schema::Str16),
    ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("instructions", wire::Schema::Str16),
    ("promptHash", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("config", wire::Schema::Map16(&wire::Schema::Dyn)),
    ("enabled", wire::Schema::Bool),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("deletedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("projectId", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `kindCandidates` over the binary wire.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__kindCandidatesWire")]
pub fn kind_candidates_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_KIND_CANDIDATES_0)?;
        let kind: Value = wire::read_value(r, &S_KIND_CANDIDATES_1)?;
        let project: Value = wire::read_value(r, &S_KIND_CANDIDATES_2)?;
        let out = &port::kind_candidates(agents, kind, project)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_KIND_CANDIDATES_OUT.inner())?;
        }
        Ok(())
    })
}

static S_AGENT_NAMED_FOR_KIND_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_FOR_KIND_1: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_FOR_KIND_2: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_FOR_KIND_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
    ("role", wire::Schema::Str16),
    ("provider", wire::Schema::Str16),
    ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("instructions", wire::Schema::Str16),
    ("promptHash", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("config", wire::Schema::Map16(&wire::Schema::Dyn)),
    ("enabled", wire::Schema::Bool),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("deletedAt", wire::Schema::OptJs(&wire::Schema::Num)),
    ("projectId", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `agentNamedForKind` over the binary wire.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentNamedForKindWire")]
pub fn agent_named_for_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_AGENT_NAMED_FOR_KIND_0)?;
        let steps: Value = wire::read_value(r, &S_AGENT_NAMED_FOR_KIND_1)?;
        let kind: Value = wire::read_value(r, &S_AGENT_NAMED_FOR_KIND_2)?;
        let out = &port::agent_named_for_kind(agents, steps, kind)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_AGENT_NAMED_FOR_KIND_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_WITH_KIND_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_KIND_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_KIND_OUT: wire::Schema = wire::Schema::Obj(&[
    ("type", wire::Schema::Str16),
    ("agentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("ownerRole", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `withKind` over the binary wire.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__withKindWire")]
pub fn with_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_WITH_KIND_0)?;
        let step: Value = wire::read_value(r, &S_WITH_KIND_1)?;
        let out = &port::with_kind(agents, step)?;
        wire::write_value(w, out, &S_WITH_KIND_OUT)?;
        Ok(())
    })
}

static S_AGENT_NAMED_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_1: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_2: wire::Schema = wire::Schema::Dyn;
static S_AGENT_NAMED_OUT: wire::Schema = wire::Schema::Dyn;

/// `agentNamed` over the binary wire.
#[wasm_bindgen(js_name = "desktop_stepagents_rs__agentNamedWire")]
pub fn agent_named_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_AGENT_NAMED_0)?;
        let name: Value = wire::read_value(r, &S_AGENT_NAMED_1)?;
        let project_id: Value = wire::read_value(r, &S_AGENT_NAMED_2)?;
        let out = &port::agent_named(agents, name, project_id)?;
        wire::write_value(w, out, &S_AGENT_NAMED_OUT)?;
        Ok(())
    })
}
