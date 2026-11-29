//! JS bindings for `apps/desktop/src/main/stepAgents.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `agentForKind`.
fn agent_for_kind_inner(
    agents: String,
    kind: Option<String>,
    project_id: Option<String>,
    options: String,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let options = crate::js::from_json(&options)?;
    let out = port::agent_for_kind(agents, kind, project_id, options)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "agentForKind")]
pub fn agent_for_kind(
    agents: String,
    kind: Option<String>,
    project_id: Option<String>,
    options: String,
) -> Result<String, JsError> {
    agent_for_kind_inner(agents, kind, project_id, options).map_err(|e| JsError::new(&e))
}

/// `kindCandidates`.
fn kind_candidates_inner(
    agents: String,
    kind: String,
    project_id: Option<String>,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let out = port::kind_candidates(agents, kind, project_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "kindCandidates")]
pub fn kind_candidates(
    agents: String,
    kind: String,
    project_id: Option<String>,
) -> Result<String, JsError> {
    kind_candidates_inner(agents, kind, project_id).map_err(|e| JsError::new(&e))
}

/// `agentNamedForKind`.
fn agent_named_for_kind_inner(
    agents: String,
    steps: String,
    kind: Option<String>,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let steps = crate::js::from_json(&steps)?;
    let out = port::agent_named_for_kind(agents, steps, kind)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "agentNamedForKind")]
pub fn agent_named_for_kind(
    agents: String,
    steps: String,
    kind: Option<String>,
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

#[wasm_bindgen(js_name = "withKind")]
pub fn with_kind(agents: String, step: String) -> Result<String, JsError> {
    with_kind_inner(agents, step).map_err(|e| JsError::new(&e))
}

/// `agentNamed`.
fn agent_named_inner(
    agents: String,
    name: Option<String>,
    project_id: Option<String>,
) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let out = port::agent_named(agents, name, project_id)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "agentNamed")]
pub fn agent_named(
    agents: String,
    name: Option<String>,
    project_id: Option<String>,
) -> Result<String, JsError> {
    agent_named_inner(agents, name, project_id).map_err(|e| JsError::new(&e))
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

static S_AGENT_FOR_KIND_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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
#[wasm_bindgen(js_name = "agentForKindWire")]
pub fn agent_for_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_AGENT_FOR_KIND_0.inner()))?;
        let kind: Option<String> = r.opt_js(|r| r.string16())?;
        let project_id: Option<String> = r.opt_js(|r| r.string16())?;
        let options: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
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

static S_KIND_CANDIDATES_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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
#[wasm_bindgen(js_name = "kindCandidatesWire")]
pub fn kind_candidates_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_KIND_CANDIDATES_0.inner()))?;
        let kind: String = r.string16()?;
        let project_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::kind_candidates(agents, kind, project_id)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_KIND_CANDIDATES_OUT.inner())?;
        }
        Ok(())
    })
}

static S_AGENT_NAMED_FOR_KIND_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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
static S_AGENT_NAMED_FOR_KIND_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("type", wire::Schema::Str16),
    ("agentId", wire::Schema::OptJs(&wire::Schema::Str16)),
]));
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
#[wasm_bindgen(js_name = "agentNamedForKindWire")]
pub fn agent_named_for_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_AGENT_NAMED_FOR_KIND_0.inner()))?;
        let steps: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_AGENT_NAMED_FOR_KIND_1.inner()))?;
        let kind: Option<String> = r.opt_js(|r| r.string16())?;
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

static S_WITH_KIND_0: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);
static S_WITH_KIND_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_KIND_OUT: wire::Schema = wire::Schema::Obj(&[
    ("type", wire::Schema::Str16),
    ("agentId", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("ownerRole", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `withKind` over the binary wire.
#[wasm_bindgen(js_name = "withKindWire")]
pub fn with_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_WITH_KIND_0.inner()))?;
        let step: serde_json::Value = wire::read_value(r, &S_WITH_KIND_1)?;
        let out = &port::with_kind(agents, step)?;
        wire::write_value(w, out, &S_WITH_KIND_OUT)?;
        Ok(())
    })
}

static S_AGENT_NAMED_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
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

/// `agentNamed` over the binary wire.
#[wasm_bindgen(js_name = "agentNamedWire")]
pub fn agent_named_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_AGENT_NAMED_0.inner()))?;
        let name: Option<String> = r.opt_js(|r| r.string16())?;
        let project_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::agent_named(agents, name, project_id)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}
